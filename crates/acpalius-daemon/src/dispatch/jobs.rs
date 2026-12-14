//! Runs the work the panel queued in the `jobs` table.

use std::io;
use std::time::Duration;

use acpalius_core::db::{self, DbError, panel};
use acpalius_core::models::{Job, JobKind, JobPayload, SiteStatus};
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure};
use crate::ssh_keys;
use crate::system::CommandRunner;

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
        let (success, message) = match self.execute(&job).await {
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
            JobKind::DeleteSite => self.delete(payload.site_id).await,
            JobKind::SyncSshKeys => self.sync_ssh_keys(payload.site_id).await,
        }
    }

    async fn provision(&self, id: SiteId) -> Result<(), Failure> {
        let result = self.build(id).await;
        let status = if result.is_ok() {
            SiteStatus::Active
        } else {
            SiteStatus::Failed
        };
        panel::set_site_status(&self.pool, id, status).await?;
        result
    }

    async fn build(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        self.cages.apply(&site).await?;
        self.vhosts.apply(&site).await?;
        self.sync_ssh_keys(id).await
    }

    async fn delete(&self, id: SiteId) -> Result<(), Failure> {
        // Vhost first, so no request reaches a half removed site.
        self.vhosts.remove(id).await?;
        ssh_keys::remove(&self.layout, id)?;
        self.cages.remove(id).await?;
        match std::fs::remove_dir_all(self.layout.web_log_dir(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        panel::delete_site_row(&self.pool, id).await?;
        Ok(())
    }

    async fn sync_ssh_keys(&self, id: SiteId) -> Result<(), Failure> {
        let keys = panel::list_ssh_keys(&self.pool, id).await?;
        ssh_keys::write(&self.layout, id, &keys)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
