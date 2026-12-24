//! Backup settings, policies, the backups that exist and the work waiting for
//! the daemon. The web process writes policies and tasks; the daemon writes
//! the settings, the backups and what became of each task, and checks every
//! row again before it acts on it.

use sqlx::Row;
use sqlx::sqlite::{SqlitePool, SqliteRow};

use super::{DbError, config};
use crate::backup::{
    BackupOrigin, BackupRun, BackupScope, BackupSettings, BackupTarget, BackupTask, Policy,
    RunItem, SAFETY_KEEP, SETTING, TaskAction, TaskStatus,
};
use crate::validation::{SiteId, ValidationError};

/// A pending task of one kind for one site and place is not queued twice.
const MAX_PENDING_PER_SITE: i64 = 12;

fn bad(what: &'static str) -> DbError {
    ValidationError::Unsupported(what).into()
}

fn json(error: serde_json::Error) -> DbError {
    DbError::Query(sqlx::Error::Decode(Box::new(error)))
}

/// The server's backup settings; the defaults until they are saved.
pub async fn settings(pool: &SqlitePool) -> Result<BackupSettings, DbError> {
    let Some(text) = config::setting(pool, SETTING).await? else {
        return Ok(BackupSettings::default());
    };
    let settings: BackupSettings = serde_json::from_str(&text).map_err(json)?;
    settings.check()?;
    Ok(settings)
}

/// Only the daemon calls this, after the places have been tried.
pub async fn save_settings(pool: &SqlitePool, settings: &BackupSettings) -> Result<(), DbError> {
    settings.check()?;
    let text = serde_json::to_string(settings).map_err(json)?;
    config::set_setting(pool, SETTING, &text).await
}

/// A site's policy; the default (off) until one is saved.
pub async fn policy(pool: &SqlitePool, site: SiteId) -> Result<Policy, DbError> {
    let row = sqlx::query(
        "SELECT enabled, frequency, weekday, scope, keep, targets
         FROM site_backup_policy WHERE site_id = ?",
    )
    .bind(site.get())
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(Policy::default());
    };
    Ok(Policy {
        enabled: row.get::<bool, _>("enabled"),
        frequency: crate::backup::BackupFrequency::parse(&row.get::<String, _>("frequency"))?,
        weekday: u8::try_from(row.get::<i64, _>("weekday")).map_err(|_| bad("weekday"))?,
        scope: BackupScope::parse(&row.get::<String, _>("scope"))?,
        keep: u8::try_from(row.get::<i64, _>("keep")).map_err(|_| bad("backups to keep"))?,
        targets: Policy::parse_targets(&row.get::<String, _>("targets")),
    })
}

pub async fn set_policy(pool: &SqlitePool, site: SiteId, policy: &Policy) -> Result<(), DbError> {
    policy.check(&settings(pool).await?)?;
    sqlx::query(
        "INSERT INTO site_backup_policy (site_id, enabled, frequency, weekday, scope, keep, targets)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (site_id) DO UPDATE SET
             enabled = excluded.enabled, frequency = excluded.frequency,
             weekday = excluded.weekday, scope = excluded.scope,
             keep = excluded.keep, targets = excluded.targets",
    )
    .bind(site.get())
    .bind(policy.enabled)
    .bind(policy.frequency.as_str())
    .bind(i64::from(policy.weekday))
    .bind(policy.scope.as_str())
    .bind(i64::from(policy.keep))
    .bind(policy.targets_text())
    .execute(pool)
    .await?;
    Ok(())
}

/// A site that is backed up on its own, and when it last was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheduled {
    pub site_id: SiteId,
    pub policy: Policy,
    pub last: Option<i64>,
}

/// Sites that are set up and whose policy is on.
pub async fn scheduled(pool: &SqlitePool) -> Result<Vec<Scheduled>, DbError> {
    let rows = sqlx::query(
        "SELECT p.site_id FROM site_backup_policy p JOIN sites s ON s.id = p.site_id
         WHERE p.enabled = 1 AND s.status IN ('active', 'suspended') ORDER BY p.site_id",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let site = SiteId::new(row.get("site_id"))?;
        out.push(Scheduled {
            site_id: site,
            policy: policy(pool, site).await?,
            last: last_scheduled(pool, site).await?,
        });
    }
    Ok(out)
}

async fn last_scheduled(pool: &SqlitePool, site: SiteId) -> Result<Option<i64>, DbError> {
    Ok(
        sqlx::query_scalar("SELECT last_scheduled_at FROM site_backup_policy WHERE site_id = ?")
            .bind(site.get())
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

pub async fn mark_scheduled(pool: &SqlitePool, site: SiteId, epoch: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE site_backup_policy SET last_scheduled_at = ? WHERE site_id = ?")
        .bind(epoch)
        .bind(site.get())
        .execute(pool)
        .await?;
    Ok(())
}

fn run_of(row: &SqliteRow) -> Result<BackupRun, DbError> {
    let items: Vec<RunItem> = serde_json::from_str(&row.get::<String, _>("items")).map_err(json)?;
    for item in &items {
        item.check()?;
    }
    Ok(BackupRun {
        id: row.get("id"),
        site_id: SiteId::new(row.get("site_id"))?,
        target: BackupTarget::parse(&row.get::<String, _>("target"))?,
        scope: BackupScope::parse(&row.get::<String, _>("scope"))?,
        origin: BackupOrigin::parse(&row.get::<String, _>("origin"))?,
        items,
        bytes: u64::try_from(row.get::<i64, _>("bytes")).unwrap_or(0),
        created_at: row.get("created_at"),
    })
}

macro_rules! run_select {
    ($tail:literal) => {
        concat!(
            "SELECT id, site_id, target, scope, origin, items, bytes, created_at FROM backup_runs ",
            $tail
        )
    };
}

/// The backups of a site, newest first.
pub async fn runs(pool: &SqlitePool, site: SiteId) -> Result<Vec<BackupRun>, DbError> {
    let rows = sqlx::query(run_select!("WHERE site_id = ? ORDER BY id DESC"))
        .bind(site.get())
        .fetch_all(pool)
        .await?;
    rows.iter().map(run_of).collect()
}

/// One backup, if it belongs to the site.
pub async fn run(pool: &SqlitePool, site: SiteId, id: i64) -> Result<BackupRun, DbError> {
    let row = sqlx::query(run_select!("WHERE site_id = ? AND id = ?"))
        .bind(site.get())
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or(DbError::NotFound)?;
    run_of(&row)
}

pub async fn add_run(
    pool: &SqlitePool,
    site: SiteId,
    target: BackupTarget,
    scope: BackupScope,
    origin: BackupOrigin,
    items: &[RunItem],
) -> Result<i64, DbError> {
    for item in items {
        item.check()?;
    }
    let bytes = items.iter().fold(0i64, |sum, item| {
        sum.saturating_add(i64::try_from(item.bytes).unwrap_or(0))
    });
    let text = serde_json::to_string(items).map_err(json)?;
    let result = sqlx::query(
        "INSERT INTO backup_runs (site_id, target, scope, origin, items, bytes)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(site.get())
    .bind(target.as_str())
    .bind(scope.as_str())
    .bind(origin.as_str())
    .bind(text)
    .bind(bytes)
    .execute(pool)
    .await?;
    Ok(result.last_insert_rowid())
}

pub async fn remove_run(pool: &SqlitePool, site: SiteId, id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM backup_runs WHERE site_id = ? AND id = ?")
        .bind(site.get())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// How many backups of all sites exist.
pub async fn count_runs(pool: &SqlitePool) -> Result<i64, DbError> {
    let row = sqlx::query("SELECT COUNT(*) AS n FROM backup_runs")
        .fetch_one(pool)
        .await?;
    Ok(row.get("n"))
}

/// The backups of a site in one place that are past what is to be kept, oldest
/// first. Safety copies and backups started by hand are counted apart, so
/// neither pushes the scheduled ones out.
pub async fn surplus(
    pool: &SqlitePool,
    site: SiteId,
    target: BackupTarget,
    keep: usize,
) -> Result<Vec<BackupRun>, DbError> {
    let rows = sqlx::query(run_select!(
        "WHERE site_id = ? AND target = ? ORDER BY id DESC"
    ))
    .bind(site.get())
    .bind(target.as_str())
    .fetch_all(pool)
    .await?;
    let mut scheduled = 0;
    let mut manual = 0;
    let mut safety = 0;
    let mut out = Vec::new();
    for row in &rows {
        let run = run_of(row)?;
        let (seen, limit) = match run.origin {
            BackupOrigin::Safety => (&mut safety, SAFETY_KEEP),
            BackupOrigin::Manual => (&mut manual, keep),
            BackupOrigin::Scheduled => (&mut scheduled, keep),
        };
        *seen += 1;
        if *seen > limit {
            out.push(run);
        }
    }
    out.reverse();
    Ok(out)
}

fn task_of(row: &SqliteRow) -> Result<BackupTask, DbError> {
    Ok(BackupTask {
        id: row.get("id"),
        site_id: SiteId::new(row.get("site_id"))?,
        action: TaskAction::parse(&row.get::<String, _>("action"))?,
        target: row.get("target"),
        scope: BackupScope::parse(&row.get::<String, _>("scope"))?,
        origin: BackupOrigin::parse(&row.get::<String, _>("origin"))?,
        run_id: row.get("run_id"),
        item: row.get("item"),
        status: TaskStatus::parse(&row.get::<String, _>("status"))?,
        message: row.get("message"),
        result: row.get("result"),
        created_at: row.get("created_at"),
    })
}

macro_rules! task_columns {
    () => {
        "id, site_id, action, target, scope, origin, run_id, item, status, message, result, created_at"
    };
}

/// Whether the site is set up: only then is there anything to back up.
async fn accepts(pool: &SqlitePool, site: SiteId) -> Result<(), DbError> {
    let status: Option<String> = sqlx::query_scalar("SELECT status FROM sites WHERE id = ?")
        .bind(site.get())
        .fetch_optional(pool)
        .await?;
    match status.as_deref() {
        Some("active" | "suspended") => Ok(()),
        Some(_) => Err(DbError::Conflict),
        None => Err(DbError::NotFound),
    }
}

/// One thing asked of the daemon.
struct Work<'a> {
    action: TaskAction,
    target: &'a str,
    scope: BackupScope,
    origin: BackupOrigin,
    run_id: Option<i64>,
    item: &'a str,
}

async fn queue(pool: &SqlitePool, site: SiteId, work: &Work<'_>) -> Result<i64, DbError> {
    let Work {
        action,
        target,
        scope,
        origin,
        run_id,
        item,
    } = *work;
    accepts(pool, site).await?;
    // The write lock first, so the limit and the duplicate check hold until
    // the task is stored.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM backup_tasks WHERE site_id = ? AND status IN ('pending', 'running')",
    )
    .bind(site.get())
    .fetch_one(&mut *tx)
    .await?;
    if pending >= MAX_PENDING_PER_SITE {
        return Err(DbError::Conflict);
    }
    // The same work asked for twice is done once.
    let same: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM backup_tasks
         WHERE site_id = ? AND action = ? AND target = ? AND scope = ? AND origin = ?
           AND run_id IS ? AND item = ? AND status IN ('pending', 'running')
         ORDER BY id LIMIT 1",
    )
    .bind(site.get())
    .bind(action.as_str())
    .bind(target)
    .bind(scope.as_str())
    .bind(origin.as_str())
    .bind(run_id)
    .bind(item)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = same {
        return Ok(id);
    }
    let result = sqlx::query(
        "INSERT INTO backup_tasks (site_id, action, target, scope, origin, run_id, item)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(site.get())
    .bind(action.as_str())
    .bind(target)
    .bind(scope.as_str())
    .bind(origin.as_str())
    .bind(run_id)
    .bind(item)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.last_insert_rowid())
}

pub async fn queue_backup(
    pool: &SqlitePool,
    site: SiteId,
    target: BackupTarget,
    scope: BackupScope,
    origin: BackupOrigin,
) -> Result<i64, DbError> {
    queue(
        pool,
        site,
        &Work {
            action: TaskAction::Backup,
            target: target.as_str(),
            scope,
            origin,
            run_id: None,
            item: "",
        },
    )
    .await
}

pub async fn queue_restore(pool: &SqlitePool, site: SiteId, run_id: i64) -> Result<i64, DbError> {
    let run = run(pool, site, run_id).await?;
    queue(
        pool,
        site,
        &Work {
            action: TaskAction::Restore,
            target: run.target.as_str(),
            scope: run.scope,
            origin: BackupOrigin::Manual,
            run_id: Some(run_id),
            item: "",
        },
    )
    .await
}

pub async fn queue_delete(pool: &SqlitePool, site: SiteId, run_id: i64) -> Result<i64, DbError> {
    let run = run(pool, site, run_id).await?;
    queue(
        pool,
        site,
        &Work {
            action: TaskAction::Delete,
            target: run.target.as_str(),
            scope: run.scope,
            origin: BackupOrigin::Manual,
            run_id: Some(run_id),
            item: "",
        },
    )
    .await
}

/// `item` is one of the backup's items, by name.
pub async fn queue_download(
    pool: &SqlitePool,
    site: SiteId,
    run_id: i64,
    item: &str,
) -> Result<i64, DbError> {
    let run = run(pool, site, run_id).await?;
    if !run.items.iter().any(|candidate| candidate.name == item) {
        return Err(DbError::NotFound);
    }
    // A copy that is still there is handed out again, not made again. An
    // expired one has no result left.
    let ready: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM backup_tasks
         WHERE site_id = ? AND action = ? AND run_id = ? AND item = ?
           AND status = 'done' AND result != ''
         ORDER BY id DESC LIMIT 1",
    )
    .bind(site.get())
    .bind(TaskAction::Download.as_str())
    .bind(run_id)
    .bind(item)
    .fetch_optional(pool)
    .await?;
    if let Some(ready) = ready {
        return Ok(ready);
    }
    queue(
        pool,
        site,
        &Work {
            action: TaskAction::Download,
            target: run.target.as_str(),
            scope: run.scope,
            origin: BackupOrigin::Manual,
            run_id: Some(run_id),
            item,
        },
    )
    .await
}

/// The next task, now marked as running.
pub async fn claim_next_task(pool: &SqlitePool) -> Result<Option<BackupTask>, DbError> {
    let row = sqlx::query(concat!(
        "UPDATE backup_tasks SET status = 'running' ",
        "WHERE id = (SELECT id FROM backup_tasks WHERE status = 'pending' ORDER BY id LIMIT 1) ",
        "RETURNING ",
        task_columns!()
    ))
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(task_of).transpose()
}

pub async fn finish_task(
    pool: &SqlitePool,
    id: i64,
    success: bool,
    message: &str,
    result: &str,
) -> Result<(), DbError> {
    let status = if success {
        TaskStatus::Done
    } else {
        TaskStatus::Failed
    };
    sqlx::query(
        "UPDATE backup_tasks SET status = ?, message = ?, result = ?,
                finished_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(status.as_str())
    .bind(message.chars().take(1000).collect::<String>())
    .bind(result)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Tasks the daemon was in the middle of when it stopped start over, except a
/// restore, which may have changed things half way: that one is failed, and the
/// safety copy made before it is there to go back to.
pub async fn settle_running_tasks(pool: &SqlitePool) -> Result<u64, DbError> {
    sqlx::query(
        "UPDATE backup_tasks SET status = 'failed', message = 'interrupted',
                finished_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE status = 'running' AND action = 'restore'",
    )
    .execute(pool)
    .await?;
    let result = sqlx::query("UPDATE backup_tasks SET status = 'pending' WHERE status = 'running'")
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

/// A site's tasks, newest first.
pub async fn tasks(
    pool: &SqlitePool,
    site: SiteId,
    limit: i64,
) -> Result<Vec<BackupTask>, DbError> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        task_columns!(),
        " FROM backup_tasks WHERE site_id = ? ORDER BY id DESC LIMIT ?"
    ))
    .bind(site.get())
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter().map(task_of).collect()
}

pub async fn task(pool: &SqlitePool, site: SiteId, id: i64) -> Result<BackupTask, DbError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        task_columns!(),
        " FROM backup_tasks WHERE site_id = ? AND id = ?"
    ))
    .bind(site.get())
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?;
    task_of(&row)
}

/// Whether something is pending or running for the site.
pub async fn busy(pool: &SqlitePool, site: SiteId) -> Result<bool, DbError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM backup_tasks WHERE site_id = ? AND status IN ('pending', 'running')",
    )
    .bind(site.get())
    .fetch_one(pool)
    .await?;
    Ok(count > 0)
}

/// Downloads prepared more than `minutes` ago: the folder of each is returned
/// once and forgotten here, so the daemon removes it.
pub async fn expire_downloads(
    pool: &SqlitePool,
    minutes: u64,
) -> Result<Vec<(i64, String)>, DbError> {
    let age = format!("-{minutes} minutes");
    let rows = sqlx::query(
        "SELECT id, result FROM backup_tasks
         WHERE action = 'download' AND result != ''
           AND finished_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)",
    )
    .bind(age)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let id: i64 = row.get("id");
        sqlx::query("UPDATE backup_tasks SET result = '' WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await?;
        out.push((id, row.get("result")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
