//! PHP branches: which are installed and on, and the installations and
//! removals asked for. The web process queues; the daemon does the work and
//! writes what is installed.

use sqlx::Row;
use sqlx::sqlite::{SqlitePool, SqliteRow};

use super::{DbError, config};
use crate::models::{JobStatus, PhpTaskAction, PhpVersion};
use crate::php_versions::{INACTIVE_SETTING, INSTALLED_SETTING, PhpTask, Queued, join, split};

macro_rules! columns {
    () => {
        "id, version, action, status, message, created_at, finished_at"
    };
}

fn task_of(row: &SqliteRow) -> Result<PhpTask, DbError> {
    Ok(PhpTask {
        id: row.get("id"),
        version: PhpVersion::parse(&row.get::<String, _>("version"))?,
        action: PhpTaskAction::parse(&row.get::<String, _>("action"))?,
        status: JobStatus::parse(&row.get::<String, _>("status"))?,
        message: row.get("message"),
        created_at: row.get("created_at"),
        finished_at: row.get("finished_at"),
    })
}

/// The branches the daemon found; `None` before it has written them.
pub async fn installed(pool: &SqlitePool) -> Result<Option<Vec<PhpVersion>>, DbError> {
    Ok(config::setting(pool, INSTALLED_SETTING)
        .await?
        .map(|text| split(&text)))
}

pub async fn set_installed(pool: &SqlitePool, versions: &[PhpVersion]) -> Result<(), DbError> {
    config::set_setting(pool, INSTALLED_SETTING, &join(versions)).await
}

/// The branches switched off.
pub async fn inactive(pool: &SqlitePool) -> Result<Vec<PhpVersion>, DbError> {
    Ok(config::setting(pool, INACTIVE_SETTING)
        .await?
        .map(|text| split(&text))
        .unwrap_or_default())
}

/// Sites that run PHP on this branch.
pub async fn sites_using(pool: &SqlitePool, version: PhpVersion) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM sites WHERE php_version = ? AND kind IN ('php', 'wordpress')",
    )
    .bind(version.as_str())
    .fetch_one(pool)
    .await?)
}

/// Switches a branch on or off. False when sites still use it, so it stays on.
pub async fn set_active(
    pool: &SqlitePool,
    version: PhpVersion,
    active: bool,
) -> Result<bool, DbError> {
    if !active && sites_using(pool, version).await? > 0 {
        return Ok(false);
    }
    let mut off = inactive(pool).await?;
    off.retain(|other| *other != version);
    if !active {
        off.push(version);
    }
    let text = if off.is_empty() {
        String::new()
    } else {
        join(&off)
    };
    config::set_setting(pool, INACTIVE_SETTING, &text).await?;
    Ok(true)
}

/// Asks for an installation or a removal. One at a time, because apt is; a
/// branch that sites use is not removed.
pub async fn queue(
    pool: &SqlitePool,
    version: PhpVersion,
    action: PhpTaskAction,
) -> Result<Queued, DbError> {
    let open: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM php_tasks WHERE status IN ('pending', 'running')")
            .fetch_one(pool)
            .await?;
    if open > 0 {
        return Ok(Queued::Busy);
    }
    if action == PhpTaskAction::Remove && sites_using(pool, version).await? > 0 {
        return Ok(Queued::InUse);
    }
    let result = sqlx::query("INSERT INTO php_tasks (version, action) VALUES (?, ?)")
        .bind(version.as_str())
        .bind(action.as_str())
        .execute(pool)
        .await?;
    Ok(Queued::Task(result.last_insert_rowid()))
}

/// The next task, now marked as running.
pub async fn claim_next(pool: &SqlitePool) -> Result<Option<PhpTask>, DbError> {
    let row = sqlx::query(concat!(
        "UPDATE php_tasks SET status = 'running' ",
        "WHERE id = (SELECT id FROM php_tasks WHERE status = 'pending' ORDER BY id LIMIT 1) ",
        "RETURNING ",
        columns!()
    ))
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(task_of).transpose()
}

pub async fn finish(
    pool: &SqlitePool,
    id: i64,
    success: bool,
    message: &str,
) -> Result<(), DbError> {
    let status = if success {
        JobStatus::Done
    } else {
        JobStatus::Failed
    };
    sqlx::query(
        "UPDATE php_tasks SET status = ?, message = ?,
                finished_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(status.as_str())
    .bind(message)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// A task a stopped daemon left running did not finish.
pub async fn settle_running(pool: &SqlitePool) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE php_tasks SET status = 'failed', message = 'interrupted',
                finished_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE status = 'running'",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The latest tasks, newest first.
pub async fn recent(pool: &SqlitePool, limit: u32) -> Result<Vec<PhpTask>, DbError> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM php_tasks ORDER BY id DESC LIMIT ?"
    ))
    .bind(i64::from(limit))
    .fetch_all(pool)
    .await?;
    rows.iter().map(task_of).collect()
}

#[cfg(test)]
mod tests;
