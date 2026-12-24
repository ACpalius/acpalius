//! The scheduled tasks of each site. The web process writes them; the daemon
//! builds timers and services from them and clears the "run now" requests.

use sqlx::sqlite::SqlitePool;

use super::{DbError, panel};
use crate::cron::{CronJob, MAX_JOBS_PER_SITE, Schedule, Task};
use crate::models::JobKind;
use crate::validation::SiteId;

struct Row {
    id: i64,
    site_id: i64,
    kind: String,
    target: String,
    args: String,
    schedule: String,
    enabled: bool,
    run_requested: bool,
}

impl Row {
    fn into_job(self) -> Result<CronJob, DbError> {
        Ok(CronJob {
            id: self.id,
            site_id: SiteId::new(self.site_id)?,
            task: Task::from_parts(&self.kind, &self.target, &self.args)?,
            schedule: Schedule::parse(&self.schedule)?,
            enabled: self.enabled,
            run_requested: self.run_requested,
        })
    }
}

/// The tasks of a site, oldest first. One that no longer passes validation
/// (the table was edited by hand) is an error, not silently skipped.
pub async fn list(pool: &SqlitePool, site: SiteId) -> Result<Vec<CronJob>, DbError> {
    let key = site.get();
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT id, site_id, kind, target, args, schedule,
                  enabled AS "enabled!: bool", run_requested AS "run_requested!: bool"
           FROM site_cron_jobs WHERE site_id = ? ORDER BY id"#,
        key
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(Row::into_job).collect()
}

/// Adds a task and queues the daemon's work; refused once the site has
/// [`MAX_JOBS_PER_SITE`], and while it is not set up.
pub async fn create(
    pool: &SqlitePool,
    site: SiteId,
    task: &Task,
    schedule: &Schedule,
) -> Result<i64, DbError> {
    let key = site.get();
    let (kind, target, args, expression) = (
        task.kind(),
        task.target().to_owned(),
        task.args_text(),
        schedule.as_str().to_owned(),
    );
    let mut tx = pool.begin().await?;
    // Writing first takes the write lock, so the checks cannot go stale.
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncCron).await?;
    let active: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM sites WHERE id = ? AND status = 'active'"#,
        key
    )
    .fetch_one(&mut *tx)
    .await?;
    if active == 0 {
        return Err(DbError::Conflict);
    }
    let count: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM site_cron_jobs WHERE site_id = ?"#,
        key
    )
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_JOBS_PER_SITE {
        return Err(DbError::LimitExceeded);
    }
    let id = sqlx::query_scalar!(
        r#"INSERT INTO site_cron_jobs (site_id, kind, target, args, schedule)
           VALUES (?, ?, ?, ?, ?) RETURNING id AS "id!: i64""#,
        key,
        kind,
        target,
        args,
        expression
    )
    .fetch_one(&mut *tx)
    .await?;
    panel::queue(&mut tx, site, JobKind::SyncCron).await?;
    tx.commit().await?;
    Ok(id)
}

/// Turns a task on or off. `NotFound` when it belongs to another site.
pub async fn set_enabled(
    pool: &SqlitePool,
    site: SiteId,
    id: i64,
    enabled: bool,
) -> Result<(), DbError> {
    let key = site.get();
    let mut tx = pool.begin().await?;
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncCron).await?;
    let done = sqlx::query!(
        "UPDATE site_cron_jobs SET enabled = ? WHERE id = ? AND site_id = ?",
        enabled,
        id,
        key
    )
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    panel::queue(&mut tx, site, JobKind::SyncCron).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn delete(pool: &SqlitePool, site: SiteId, id: i64) -> Result<(), DbError> {
    let key = site.get();
    let mut tx = pool.begin().await?;
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncCron).await?;
    let done = sqlx::query!(
        "DELETE FROM site_cron_jobs WHERE id = ? AND site_id = ?",
        id,
        key
    )
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    panel::queue(&mut tx, site, JobKind::SyncCron).await?;
    tx.commit().await?;
    Ok(())
}

/// Asks for one start of the task, ahead of its schedule.
pub async fn request_run(pool: &SqlitePool, site: SiteId, id: i64) -> Result<(), DbError> {
    let key = site.get();
    let mut tx = pool.begin().await?;
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncCron).await?;
    let status: String = sqlx::query_scalar("SELECT status FROM sites WHERE id = ?")
        .bind(key)
        .fetch_one(&mut *tx)
        .await?;
    if status == "suspended" {
        return Err(DbError::Conflict);
    }
    let done = sqlx::query!(
        "UPDATE site_cron_jobs SET run_requested = 1 WHERE id = ? AND site_id = ?",
        id,
        key
    )
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    panel::queue(&mut tx, site, JobKind::SyncCron).await?;
    tx.commit().await?;
    Ok(())
}

/// The daemon has started the task.
pub async fn clear_run_request(pool: &SqlitePool, site: SiteId, id: i64) -> Result<(), DbError> {
    let key = site.get();
    sqlx::query!(
        "UPDATE site_cron_jobs SET run_requested = 0 WHERE id = ? AND site_id = ?",
        id,
        key
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
