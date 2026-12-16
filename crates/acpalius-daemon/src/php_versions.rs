//! Installing and removing whole PHP branches, one at a time. The web process
//! queues the work; this module does it with apt (the `ondrej/php`
//! repository), without a shell, and writes what is installed to state.db for
//! the panel to read. Every branch comes with the ionCube loader, switched off.

use std::fs;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use acpalius_core::db::{DbError, php_versions as store};
use acpalius_core::models::{PhpTaskAction, PhpVersion};
use acpalius_core::php_versions::PhpTask;
use sqlx::SqlitePool;

use crate::atomic::StagedFile;
use crate::layout::Layout;
use crate::php_config;
use crate::system::{CommandOutput, CommandRunner};

const POLL: Duration = Duration::from_secs(3);
const REPOSITORY: Duration = Duration::from_secs(300);
const UPDATE: Duration = Duration::from_secs(600);
const INSTALL: Duration = Duration::from_secs(1800);
const MODULE: Duration = Duration::from_secs(900);
const DOWNLOAD: Duration = Duration::from_secs(300);
const NOISELESS: &[(&str, &str)] = &[("DEBIAN_FRONTEND", "noninteractive"), ("LC_ALL", "C")];
/// What a branch cannot run without.
const ESSENTIAL: [&str; 3] = ["fpm", "cli", "common"];
/// Modules sites commonly need. A branch lacks some of them (`json` is part
/// of PHP 8, `xmlrpc` is gone), so a missing package is skipped.
const OPTIONAL: [&str; 27] = [
    "apcu",
    "bcmath",
    "bz2",
    "curl",
    "gd",
    "gmp",
    "igbinary",
    "imagick",
    "imap",
    "intl",
    "json",
    "ldap",
    "mbstring",
    "memcached",
    "mysql",
    "opcache",
    "pgsql",
    "readline",
    "redis",
    "soap",
    "sqlite3",
    "tidy",
    "xml",
    "xsl",
    "yaml",
    "zip",
    "mongodb",
];
const IONCUBE_DIR: &str = "/usr/local/lib/acpalius-ioncube";
const IONCUBE_URL: &str = "https://downloads.ioncube.com/loader_downloads/";

fn first_line(output: &CommandOutput) -> String {
    output
        .stderr
        .lines()
        .chain(output.stdout.lines())
        .find(|line| !line.trim().is_empty())
        .map_or_else(
            || "the command failed".into(),
            |line| line.chars().take(300).collect(),
        )
}

pub struct Versions<R> {
    pool: SqlitePool,
    layout: Arc<Layout>,
    runner: Arc<R>,
}

impl<R: CommandRunner> Versions<R> {
    pub fn new(pool: SqlitePool, layout: Arc<Layout>, runner: Arc<R>) -> Self {
        Self {
            pool,
            layout,
            runner,
        }
    }

    /// The branches whose FPM program is on the server.
    pub fn found(&self) -> Vec<PhpVersion> {
        PhpVersion::ALL
            .iter()
            .copied()
            .filter(|version| {
                self.layout
                    .root
                    .join(format!("usr/sbin/php-fpm{}", version.as_str()))
                    .is_file()
            })
            .collect()
    }

    /// Writes what is installed for the panel.
    pub async fn publish(&self) -> Result<(), DbError> {
        store::set_installed(&self.pool, &self.found()).await
    }

    async fn apt(&self, args: &[&str], wait: Duration) -> Result<(), String> {
        let mut full = vec!["-y", "-o", "DPkg::Lock::Timeout=300"];
        full.extend_from_slice(args);
        let output = self
            .runner
            .run_with("apt-get", &full, NOISELESS, wait)
            .await
            .map_err(|error| format!("apt-get could not be run: {error}"))?;
        if output.success {
            Ok(())
        } else {
            Err(first_line(&output))
        }
    }

    fn repository_present(&self) -> bool {
        fs::read_dir(self.layout.root.join("etc/apt/sources.list.d")).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().contains("ondrej"))
        })
    }

    async fn install(&self, version: PhpVersion) -> Result<(), String> {
        let name = version.as_str();
        if !self.repository_present() {
            let output = self
                .runner
                .run_with(
                    "add-apt-repository",
                    &["-y", "ppa:ondrej/php"],
                    NOISELESS,
                    REPOSITORY,
                )
                .await
                .map_err(|error| format!("the PHP repository could not be added: {error}"))?;
            if !output.success {
                return Err(first_line(&output));
            }
        }
        self.apt(&["update"], UPDATE).await?;

        let essential: Vec<String> = ESSENTIAL
            .iter()
            .map(|part| format!("php{name}-{part}"))
            .collect();
        let mut args = vec!["install", "--no-install-recommends"];
        args.extend(essential.iter().map(String::as_str));
        self.apt(&args, INSTALL).await?;

        let optional: Vec<String> = OPTIONAL
            .iter()
            .map(|part| format!("php{name}-{part}"))
            .collect();
        let mut args = vec!["install", "--no-install-recommends"];
        args.extend(optional.iter().map(String::as_str));
        if self.apt(&args, INSTALL).await.is_err() {
            // One of them does not exist for this branch; take the others.
            for package in &optional {
                let single = ["install", "--no-install-recommends", package.as_str()];
                if let Err(error) = self.apt(&single, MODULE).await {
                    tracing::info!(%package, %error, "PHP module package skipped");
                }
            }
        }

        // The packages start a pool of their own; every site has its own.
        let service = format!("php{name}-fpm");
        if let Err(error) = self
            .runner
            .run("systemctl", &["disable", "--now", service.as_str()])
            .await
        {
            tracing::warn!(%error, %service, "the shared FPM service was not switched off");
        }

        if let Err(error) = self.ioncube_for(version).await {
            tracing::warn!(php_version = name, %error, "ionCube was not set up");
        }
        php_config::record_modules(&self.pool, &self.layout, version)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Puts the ionCube loader of this branch in place, off. It cannot be
    /// built for every branch (the newest may have no loader yet), so a
    /// branch without one simply has no such module.
    async fn ioncube_for(&self, version: PhpVersion) -> Result<(), String> {
        let name = version.as_str();
        let dir = self.layout.root.join(IONCUBE_DIR.trim_start_matches('/'));
        let loader = format!("ioncube_loader_lin_{name}.so");
        // Downloaded once; a branch it has no loader for is not asked again.
        let fetched_before = fs::read_dir(&dir).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("ioncube_loader_lin_")
            })
        });
        if !fetched_before {
            let archive = match std::env::consts::ARCH {
                "x86_64" => "ioncube_loaders_lin_x86-64.tar.gz",
                "aarch64" => "ioncube_loaders_lin_aarch64.tar.gz",
                other => return Err(format!("no ionCube loader for {other}")),
            };
            fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
            let file = dir.join("loaders.tar.gz");
            let file_text = file.to_string_lossy().into_owned();
            let dir_text = dir.to_string_lossy().into_owned();
            let url = format!("{IONCUBE_URL}{archive}");
            let fetched = self
                .runner
                .run_with(
                    "curl",
                    &[
                        "--proto",
                        "=https",
                        "--tlsv1.2",
                        "-fsSL",
                        "-o",
                        file_text.as_str(),
                        url.as_str(),
                    ],
                    &[],
                    DOWNLOAD,
                )
                .await
                .map_err(|error| error.to_string())?;
            if !fetched.success {
                return Err(first_line(&fetched));
            }
            let unpacked = self
                .runner
                .run(
                    "tar",
                    &[
                        "-xzf",
                        file_text.as_str(),
                        "-C",
                        dir_text.as_str(),
                        "--strip-components=1",
                    ],
                )
                .await
                .map_err(|error| error.to_string())?;
            let _ = fs::remove_file(&file);
            if !unpacked.success {
                return Err(first_line(&unpacked));
            }
        }
        if !dir.join(&loader).is_file() {
            return Err(format!("ionCube has no loader for PHP {name}"));
        }
        // Loaded first of the zend extensions; only an administrator links it.
        let text = format!(
            "; ionCube Loader, set up by ACpalius; off until switched on\n\
             ; priority=00\n\
             zend_extension={IONCUBE_DIR}/{loader}\n"
        );
        let target = self
            .layout
            .root
            .join(format!("etc/php/{name}/mods-available/ioncube.ini"));
        let staged = StagedFile::write(target.clone(), target.with_extension("ini.tmp"), &text)
            .map_err(|error| error.to_string())?;
        staged
            .commit()
            .and_then(crate::atomic::Committed::discard)
            .map_err(|error| error.to_string())
    }

    async fn remove(&self, version: PhpVersion) -> Result<(), String> {
        let name = version.as_str();
        if store::sites_using(&self.pool, version)
            .await
            .map_err(|error| error.to_string())?
            > 0
        {
            return Err("sites still use this PHP branch".into());
        }
        let pattern = format!("^php{}-", name.replace('.', "\\."));
        self.apt(&["purge", pattern.as_str()], INSTALL).await?;
        match fs::remove_dir_all(self.layout.root.join(format!("etc/php/{name}"))) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        php_config::forget(&self.pool, version)
            .await
            .map_err(|error| error.to_string())?;
        store::set_active(&self.pool, version, true)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn run_task(&self, task: &PhpTask) -> Result<(), String> {
        match task.action {
            PhpTaskAction::Install => self.install(task.version).await,
            PhpTaskAction::Remove => self.remove(task.version).await,
        }
    }

    /// Gives the branches that were installed without it the ionCube loader,
    /// off, so that every branch has one.
    async fn ensure_ioncube(&self) {
        for version in self.found() {
            let ini = self.layout.root.join(format!(
                "etc/php/{}/mods-available/ioncube.ini",
                version.as_str()
            ));
            if ini.is_file() {
                continue;
            }
            match self.ioncube_for(version).await {
                Ok(()) => {
                    if let Err(error) =
                        php_config::record_modules(&self.pool, &self.layout, version).await
                    {
                        tracing::warn!(%error, "the ionCube state was not recorded");
                    }
                }
                Err(error) => {
                    tracing::info!(php_version = version.as_str(), %error, "no ionCube loader");
                }
            }
        }
    }

    /// The next task, if there is one. `false` when the queue is empty.
    pub async fn run_next(&self) -> Result<bool, DbError> {
        let Some(task) = store::claim_next(&self.pool).await? else {
            return Ok(false);
        };
        let result = self.run_task(&task).await;
        self.publish().await?;
        match result {
            Ok(()) => {
                tracing::info!(
                    php_version = task.version.as_str(),
                    action = task.action.as_str(),
                    "PHP branch task done"
                );
                store::finish(&self.pool, task.id, true, "").await?;
            }
            Err(message) => {
                tracing::warn!(php_version = task.version.as_str(), action = task.action.as_str(), %message, "PHP branch task failed");
                store::finish(&self.pool, task.id, false, &message).await?;
            }
        }
        Ok(true)
    }

    /// Works through the queue until `shutdown` resolves; a task that has
    /// started is finished first.
    pub async fn work(&self, shutdown: impl std::future::Future<Output = ()>) {
        if let Err(error) = store::settle_running(&self.pool).await {
            tracing::error!(%error, "PHP tasks could not be settled");
        }
        self.ensure_ioncube().await;
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                () = &mut shutdown => return,
                () = tokio::time::sleep(POLL) => {}
            }
            loop {
                match self.run_next().await {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        tracing::error!(%error, "PHP task queue failed");
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
