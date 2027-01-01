//! Runs the work the panel queued in the `jobs` table.

use std::io;
use std::time::Duration;

use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, DbError, access, config, panel, services};
use acpalius_core::models::{DatabaseStatus, Job, JobKind, JobPayload, SiteStatus};
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure};
use crate::database;
use crate::egress;
use crate::ssh_keys;
use crate::system::CommandRunner;
use crate::varnish::Cached;
use crate::watchdog::notify::Alert;
use crate::webserver::ApplyError;

const POLL: Duration = Duration::from_secs(1);

impl<R: CommandRunner> Dispatcher<R> {
    /// Processes queued jobs until `shutdown` resolves. A job that has started
    /// is always finished first.
    pub async fn work(&self, shutdown: impl Future<Output = ()>) {
        match panel::requeue_running_jobs(&self.pool).await {
            Ok(0) => {}
            Ok(count) => tracing::warn!(count, "restarting interrupted jobs"),
            Err(error) => tracing::error!(%error, "could not requeue interrupted jobs"),
        }
        tokio::pin!(shutdown);
        loop {
            let busy = self.run_next_job().await.unwrap_or_else(|error| {
                tracing::error!(%error, "job queue unavailable");
                false
            });
            let pause = if busy { Duration::ZERO } else { POLL };
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// `false` when the queue is empty.
    pub async fn run_next_job(&self) -> Result<bool, DbError> {
        let Some(job) = db::claim_next_job(&self.pool).await? else {
            return Ok(false);
        };
        let result = self.execute(&job).await;
        let failed = result.is_err();
        let (success, message) = match result {
            Ok(()) => {
                tracing::info!(job = job.id, kind = %job.job_type, "job done");
                (true, String::new())
            }
            Err(error) => {
                tracing::error!(job = job.id, kind = %job.job_type, %error, "job failed");
                (false, error.public().1)
            }
        };
        db::finish_job(&self.pool, job.id, success, &message).await?;
        if failed {
            let alert = Alert {
                severity: Severity::Warning,
                source: "job".into(),
                message: format!("task {} ({}) failed", job.id, job.job_type),
                announce: true,
            };
            self.notifier().deliver(&alert).await;
        }
        Ok(true)
    }

    /// The row was written by the unprivileged panel: only a known job type
    /// with a bare site id is accepted.
    async fn execute(&self, job: &Job) -> Result<(), Failure> {
        let kind = JobKind::parse(&job.job_type).map_err(|_| Failure::BadJob)?;
        let payload: JobPayload =
            serde_json::from_str(&job.payload_json).map_err(|_| Failure::BadJob)?;
        let _gate = self.gate.lock().await;
        match kind {
            JobKind::ProvisionSite => self.provision(payload.site_id).await,
            JobKind::DeleteSite => {
                self.delete(payload.site_id).await?;
                // Its FTP accounts went with it.
                self.sync_ftp().await
            }
            JobKind::SyncSshKeys => self.sync_ssh_keys(payload.site_id).await,
            JobKind::SyncDatabases => self.sync_databases(payload.site_id).await,
            JobKind::SyncRedis => self.sync_redis(payload.site_id).await,
            JobKind::ApplySite => {
                // Suspending closes the site's FTP accounts, resuming opens
                // them, whatever happens to the rest.
                let ftp = self.sync_ftp().await;
                self.apply_site(payload.site_id).await?;
                ftp
            }
            JobKind::FlushRedis => self.flush_redis(payload.site_id).await,
            JobKind::PurgeVarnish => self.purge_varnish(payload.site_id).await,
            JobKind::SyncCron => self.sync_cron(payload.site_id).await,
            JobKind::SyncFtp => self.sync_ftp().await,
        }
    }

    async fn provision(&self, id: SiteId) -> Result<(), Failure> {
        if let Err(error) = self.build(id).await {
            panel::set_site_status(&self.pool, id, SiteStatus::Failed).await?;
            return Err(error);
        }
        panel::set_site_status(&self.pool, id, SiteStatus::Active).await?;
        if let Err(error) = self.copy_content(id).await {
            panel::set_site_status(&self.pool, id, SiteStatus::Failed).await?;
            return Err(error);
        }
        if let Err(error) = self.sync_site_users(None).await {
            panel::set_site_status(&self.pool, id, SiteStatus::Failed).await?;
            return Err(error);
        }
        Ok(())
    }

    async fn build(&self, id: SiteId) -> Result<(), Failure> {
        self.apply_site(id).await?;
        self.sync_ssh_keys(id).await?;
        self.sync_redis(id).await?;
        self.sync_databases(id).await
    }

    /// Pool, unit and vhost as the site's settings say.
    pub(super) async fn apply_site(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        let config = config::site_config(&self.pool, id).await?;
        // A suspended site's tasks stop before anything that could fail.
        if site.status == SiteStatus::Suspended {
            self.sync_cron(id).await?;
        }
        self.cages.apply(&site, &config.php).await?;
        // The cache knows the site before the vhost sends requests to it, and
        // forgets it only after the vhost stopped.
        if site.varnish_enabled {
            self.sync_varnish(None).await?;
        }
        self.ensure_certificate_files(id).await?;
        self.vhosts.apply(&site, &config).await?;
        self.sync_egress(Some(id), None).await?;
        if !site.varnish_enabled {
            self.sync_varnish(None).await?;
        }
        // The PHP binary of a task follows the site's version.
        self.sync_cron(id).await?;
        self.sync_database_limits(id).await
    }

    /// The ceilings of the site's database users follow the site's limits. A
    /// site with no ceilings asks too, so that ones it had are taken away; the
    /// engine being down then does not stop the rest of the job.
    async fn sync_database_limits(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        let isolation = site.limits.isolation();
        for database in services::list_databases(&self.pool, id).await? {
            if database.status != DatabaseStatus::Active {
                continue;
            }
            match database::set_limits(self.runner.as_ref(), &database, isolation).await {
                Ok(()) => {}
                Err(error) if isolation.limits_database() => return Err(Failure::Database(error)),
                Err(error) => {
                    tracing::warn!(database = %database.name, %error, "database ceilings were not cleared");
                }
            }
        }
        Ok(())
    }

    async fn sync_egress(
        &self,
        applying: Option<SiteId>,
        leaving: Option<SiteId>,
    ) -> Result<(), Failure> {
        let mut sites = access::egress_sites(&self.pool, applying, leaving).await?;
        // A failed setup may have made the account. nft refuses names it does
        // not know, so only those that are there.
        for (user, egress) in access::failed_egress_sites(&self.pool, applying, leaving).await? {
            let known = self.runner.run("id", &["-u", user.as_str()]).await;
            if known.is_ok_and(|output| output.success) {
                sites.push((user, egress));
            }
        }
        egress::apply(self.runner.as_ref(), self.server.layout(), &sites).await?;
        Ok(())
    }

    /// The rules do not survive a restart of the server.
    pub(super) async fn restore_egress(&self) {
        if let Err(error) = self.sync_egress(None, None).await {
            tracing::error!(error = %error.public().1, "outgoing rules could not be restored");
        }
    }

    /// The VCL of all sites that use the cache, but for `leaving`.
    async fn sync_varnish(&self, leaving: Option<SiteId>) -> Result<(), Failure> {
        let mut cached = Vec::new();
        for site in panel::list_sites(&self.pool).await? {
            if site.varnish_enabled && Some(site.id) != leaving {
                cached.push(Cached {
                    exclusions: access::cache_exclusions(&self.pool, site.id).await?,
                    domain: site.domain,
                });
            }
        }
        self.varnish.sync(&cached).await?;
        Ok(())
    }

    async fn purge_varnish(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        self.vhosts.purge_pages(&site)?;
        if site.varnish_enabled {
            self.varnish.purge(&site.domain).await?;
        }
        Ok(())
    }

    /// As the site user, who owns the socket.
    async fn flush_redis(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        if !site.redis_enabled || site.status == SiteStatus::Failed {
            return Ok(());
        }
        let user = site.site_user.as_str();
        let socket = id.redis_socket(&site.site_user);
        let args = ["-u", user, "--", "redis-cli", "-s", &socket, "flushall"];
        let output = self.runner.run("runuser", &args).await?;
        if output.success {
            Ok(())
        } else {
            Err(Failure::Apply(ApplyError::CommandFailed {
                tool: "redis-cli".into(),
                output: output.stderr,
            }))
        }
    }

    async fn delete(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        // Vhost first, so no request reaches a half removed site.
        self.vhosts.remove(id).await?;
        crate::certificates::remove_files(&self.layout, id)?;
        self.sync_varnish(Some(id)).await?;
        // Before the account goes: the rules name it.
        self.sync_egress(None, Some(id)).await?;
        self.sync_site_users(Some(id)).await?;
        ssh_keys::remove(&self.layout, &site.site_user)?;
        // While the record exists: a failed drop can then be retried.
        self.remove_databases(id).await?;
        self.redis.remove(&site.site_user).await?;
        self.redis.remove_memcached(&site.site_user).await?;
        self.cron.remove_all(&site.site_user).await?;
        self.cages.remove(id, &site.site_user).await?;
        match std::fs::remove_dir_all(self.layout.web_log_dir(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        panel::delete_site_row(&self.pool, id).await?;
        Ok(())
    }

    pub(super) async fn sync_ssh_keys(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        let keys = panel::list_ssh_keys(&self.pool, id).await?;
        if ssh_keys::write(&self.layout, &site.site_user, &keys)? {
            // An open session outlives its key. Only sshd's own processes end:
            // PHP, cron and Redis of the site keep running.
            let ended = self
                .runner
                .run(
                    "pkill",
                    &[
                        "-KILL",
                        "-u",
                        site.site_user.as_str(),
                        "-x",
                        "sshd|sshd-session|sftp-server",
                    ],
                )
                .await;
            // Exit code 1 is nobody signed in.
            if let Err(error) = ended {
                tracing::warn!(%error, "open SSH sessions could not be ended");
            }
        }
        Ok(())
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn sync_redis(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        if site.redis_enabled {
            // A site that was never set up may carry somebody else's name, and
            // its service would run as them. A retry sets it up.
            if site.status == SiteStatus::Failed {
                return Ok(());
            }
            let memory = services::redis_memory_mb(&self.pool, id).await?;
            self.redis.apply(&site, memory).await?;
        } else {
            self.redis.remove(&site.site_user).await?;
        }
        match services::memcached_mb(&self.pool, id).await? {
            0 => self.redis.remove_memcached(&site.site_user).await?,
            _ if site.status == SiteStatus::Failed || !self.redis.memcached_installed() => {}
            memory => self.redis.apply_memcached(&site, memory).await?,
        }
        Ok(())
    }

    /// Makes the servers match the rows. Every row is tried; the first failure
    /// is the job's result.
    pub(super) async fn sync_databases(&self, id: SiteId) -> Result<(), Failure> {
        let mut first_failure = None;
        let isolation = db::get_site(&self.pool, id).await?.limits.isolation();
        for database in services::list_databases(&self.pool, id).await? {
            let deleting = database.status == DatabaseStatus::Deleting;
            let result = if deleting {
                database::remove(self.runner.as_ref(), &database).await
            } else {
                database::apply_limited(self.runner.as_ref(), &database, isolation).await
            };
            match result {
                Ok(()) if deleting => {
                    services::delete_database_row(&self.pool, database.id).await?;
                }
                Ok(()) => {
                    for gone in database.others.iter().filter(|one| one.deleting) {
                        services::delete_database_user_row(&self.pool, gone.id).await?;
                    }
                    let status = DatabaseStatus::Active;
                    services::set_database_status(&self.pool, database.id, status).await?;
                }
                Err(error) => {
                    tracing::error!(database = %database.name, %error, "database sync failed");
                    let status = DatabaseStatus::Failed;
                    services::set_database_status(&self.pool, database.id, status).await?;
                    first_failure.get_or_insert(Failure::Database(error));
                }
            }
        }
        first_failure.map_or(Ok(()), Err)
    }

    async fn remove_databases(&self, id: SiteId) -> Result<(), Failure> {
        for database in services::list_databases(&self.pool, id).await? {
            database::remove(self.runner.as_ref(), &database)
                .await
                .map_err(Failure::Database)?;
            services::delete_database_row(&self.pool, database.id).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
