//! Scheduled tasks: building their timers from `state.db`, starting one on
//! request, and telling the panel how they last ran.

use acpalius_core::cron::CronJob;
use acpalius_core::db::cron as store;
use acpalius_core::db::{self, DbError};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::SiteStatus;
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure};
use crate::system::CommandRunner;

/// The tasks of a site as they should run: none while it is suspended.
async fn wanted(
    pool: &sqlx::sqlite::SqlitePool,
    id: SiteId,
    status: SiteStatus,
) -> Result<Vec<CronJob>, DbError> {
    let mut jobs = store::list(pool, id).await?;
    if status == SiteStatus::Suspended {
        for job in &mut jobs {
            job.enabled = false;
        }
    }
    Ok(jobs)
}

impl<R: CommandRunner> Dispatcher<R> {
    /// Units for every task of the site, then the tasks the panel asked to
    /// start now. A site that is not set up has none.
    pub(super) async fn sync_cron(&self, id: SiteId) -> Result<(), Failure> {
        let site = db::get_site(&self.pool, id).await?;
        if !matches!(site.status, SiteStatus::Active | SiteStatus::Suspended) {
            return Ok(());
        }
        let jobs = wanted(&self.pool, id, site.status).await?;
        self.cron.sync(&site, &jobs).await?;
        for job in jobs.iter().filter(|job| job.run_requested) {
            // The request is spent either way; a start that failed is logged.
            // A suspended site runs nothing, asked for or not.
            if site.status == SiteStatus::Active
                && let Err(error) = self.cron.start(&site, job).await
            {
                tracing::warn!(site_id = %id, task = job.id, %error, "could not start the task");
            }
            store::clear_run_request(&self.pool, id, job.id).await?;
        }
        Ok(())
    }

    pub(super) async fn cron_is_current(&self, id: SiteId) -> Result<bool, Failure> {
        let site = db::get_site(&self.pool, id).await?;
        let jobs = wanted(&self.pool, id, site.status).await?;
        Ok(self.cron.is_current(&site, &jobs)?)
    }

    pub(super) async fn cron_log(
        &self,
        id: SiteId,
        job: i64,
    ) -> Result<DaemonResponse, (ErrorCode, String)> {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|error| Failure::from(error).public())?;
        let jobs = store::list(&self.pool, id)
            .await
            .map_err(|error| Failure::from(error).public())?;
        // Only a task of this site, and only once its account exists.
        let known = jobs.iter().any(|known| known.id == job)
            && matches!(site.status, SiteStatus::Active | SiteStatus::Suspended);
        if !known {
            return Err((ErrorCode::Refused, "no such task".into()));
        }
        let text = self
            .cron
            .log(&site.site_user, job)
            .await
            .map_err(|error| Failure::from(error).public())?;
        Ok(DaemonResponse::CronLog { text })
    }

    /// Whether `script` is a file in the project folder of the site. The panel
    /// cannot read the site's folder itself, so it asks here before saving a task.
    pub(super) async fn cron_check(
        &self,
        id: SiteId,
        script: &str,
    ) -> Result<DaemonResponse, (ErrorCode, String)> {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|error| Failure::from(error).public())?;
        // The same rules a stored task has to meet: relative, no `..`.
        let script = acpalius_core::cron::ScriptPath::parse(script)
            .map_err(|error| (ErrorCode::BadRequest, error.to_string()))?;
        let project = self.layout.site_project_dir(&site.site_user, &site.domain);
        let path = std::path::Path::new(&project).join(script.as_str());
        // Asked as the site user: a link the site planted shows it nothing that
        // it could not see itself.
        let found = self
            .runner
            .run(
                "runuser",
                &[
                    "-u",
                    site.site_user.as_str(),
                    "--",
                    "test",
                    "-f",
                    &path.display().to_string(),
                ],
            )
            .await;
        match found {
            Ok(output) if output.success => Ok(DaemonResponse::Done),
            _ => Err((ErrorCode::NotFound, "no such file".into())),
        }
    }

    pub(super) async fn cron_status(
        &self,
        id: SiteId,
    ) -> Result<DaemonResponse, (ErrorCode, String)> {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|error| Failure::from(error).public())?;
        let jobs = store::list(&self.pool, id)
            .await
            .map_err(|error| Failure::from(error).public())?;
        Ok(DaemonResponse::Cron {
            runs: self.cron.status(&site.site_user, &jobs).await,
        })
    }
}
