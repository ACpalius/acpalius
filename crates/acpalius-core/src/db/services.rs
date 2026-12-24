//! Databases and Redis of a site. As in [`super::panel`], every change the
//! daemon has to act on is recorded together with its job.

use sqlx::sqlite::SqlitePool;

use super::isolation::require_budgets_of_site;
use super::panel::{ensure_site_accepts, queue};
use super::{DbError, conflict_on_duplicate};
use crate::dbauth::DbVerifier;
use crate::models::{DatabaseStatus, DbEngine, JobKind, RedisMemory};
use crate::validation::{DbName, SiteId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    pub id: i64,
    pub site_id: SiteId,
    pub name: DbName,
    /// The user the application signs in as; limited to this database.
    pub user: DbName,
    pub verifier: DbVerifier,
    pub status: DatabaseStatus,
    pub created_at: String,
}

impl Database {
    pub fn engine(&self) -> DbEngine {
        self.verifier.engine()
    }
}

struct DatabaseRow {
    id: i64,
    site_id: i64,
    engine: String,
    db_name: String,
    db_user: String,
    password_hash: String,
    status: String,
    created_at: String,
}

/// Checked again on the way out: the web process can write this file, and
/// these values end up in SQL run by the database superuser.
impl TryFrom<DatabaseRow> for Database {
    type Error = DbError;

    fn try_from(row: DatabaseRow) -> Result<Self, Self::Error> {
        let site_id = SiteId::new(row.site_id)?;
        let engine = DbEngine::parse(&row.engine)?;
        Ok(Self {
            id: row.id,
            site_id,
            name: DbName::parse(site_id, &row.db_name)?,
            user: DbName::parse(site_id, &row.db_user)?,
            verifier: DbVerifier::parse(engine, &row.password_hash)?,
            status: DatabaseStatus::parse(&row.status)?,
            created_at: row.created_at,
        })
    }
}

pub const MAX_DATABASES_PER_SITE: i64 = 20;

pub async fn list_databases(pool: &SqlitePool, site: SiteId) -> Result<Vec<Database>, DbError> {
    let key = site.get();
    let rows = sqlx::query_as!(
        DatabaseRow,
        r#"SELECT id AS "id!", site_id, engine, db_name, db_user, password_hash, status, created_at
           FROM databases WHERE site_id = ? ORDER BY id"#,
        key
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(Database::try_from).collect()
}

/// Returns the database id and the job id.
pub async fn create_database(
    pool: &SqlitePool,
    site: SiteId,
    name: &DbName,
    user: &DbName,
    verifier: &DbVerifier,
) -> Result<(i64, i64), DbError> {
    let key = site.get();
    let engine = verifier.engine().as_str();
    let (name, user, hash) = (name.as_str(), user.as_str(), verifier.as_str());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    // Every database user has its own ceilings; without a count they add up.
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM databases WHERE site_id = ?")
        .bind(key)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_DATABASES_PER_SITE {
        return Err(DbError::LimitExceeded);
    }
    let inserted = sqlx::query!(
        "INSERT INTO databases (site_id, engine, db_name, db_user, password_hash)
         VALUES (?, ?, ?, ?, ?)",
        key,
        engine,
        name,
        user,
        hash
    )
    .execute(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok((inserted.last_insert_rowid(), job))
}

/// Returns the job id. The verifier must be for the database's engine.
pub async fn set_database_verifier(
    pool: &SqlitePool,
    site: SiteId,
    database: i64,
    verifier: &DbVerifier,
) -> Result<i64, DbError> {
    let key = site.get();
    let engine = verifier.engine().as_str();
    let hash = verifier.as_str();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    let changed = sqlx::query!(
        "UPDATE databases SET password_hash = ?, status = 'pending'
         WHERE id = ? AND site_id = ? AND engine = ? AND status != 'deleting'",
        hash,
        database,
        key,
        engine
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok(job)
}

/// Returns the job id.
pub async fn request_database_removal(
    pool: &SqlitePool,
    site: SiteId,
    database: i64,
) -> Result<i64, DbError> {
    let key = site.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    let changed = sqlx::query!(
        "UPDATE databases SET status = 'deleting' WHERE id = ? AND site_id = ?",
        database,
        key
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok(job)
}

/// The daemon's verdict. A row marked for removal stays marked.
pub async fn set_database_status(
    pool: &SqlitePool,
    database: i64,
    status: DatabaseStatus,
) -> Result<(), DbError> {
    let status = status.as_str();
    sqlx::query!(
        "UPDATE databases SET status = ? WHERE id = ? AND status != 'deleting'",
        status,
        database
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_database_row(pool: &SqlitePool, database: i64) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM databases WHERE id = ?", database)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn redis_memory_mb(pool: &SqlitePool, site: SiteId) -> Result<RedisMemory, DbError> {
    let key = site.get();
    let mb = sqlx::query_scalar!("SELECT redis_memory_mb FROM sites WHERE id = ?", key)
        .fetch_optional(pool)
        .await?
        .ok_or(DbError::NotFound)?;
    Ok(RedisMemory::new(u32::try_from(mb).unwrap_or(0))?)
}

/// Returns the job id.
pub async fn set_redis(
    pool: &SqlitePool,
    site: SiteId,
    enabled: bool,
    memory: RedisMemory,
) -> Result<i64, DbError> {
    let key = site.get();
    let mb = i64::from(memory.get());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncRedis).await?;
    sqlx::query!(
        "UPDATE sites SET redis_enabled = ?, redis_memory_mb = ? WHERE id = ?",
        enabled,
        mb,
        key
    )
    .execute(&mut *tx)
    .await?;
    if enabled {
        require_budgets_of_site(&mut tx, site).await?;
    }
    let job = queue(&mut tx, site, JobKind::SyncRedis).await?;
    tx.commit().await?;
    Ok(job)
}

#[cfg(test)]
mod tests;
