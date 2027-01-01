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
    /// What `user` may do.
    pub read_only: bool,
    /// Further sign-ins for the same database.
    pub others: Vec<DbUser>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbUser {
    pub id: i64,
    pub user: DbName,
    pub verifier: DbVerifier,
    pub read_only: bool,
    pub deleting: bool,
}

impl Database {
    /// Every sign-in that stays: its id (0 is the database's own), its name,
    /// and whether it only reads.
    pub fn accounts(&self) -> Vec<(i64, &DbName, bool)> {
        std::iter::once((0, &self.user, self.read_only))
            .chain(
                self.others
                    .iter()
                    .filter(|one| !one.deleting)
                    .map(|one| (one.id, &one.user, one.read_only)),
            )
            .collect()
    }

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
            read_only: false,
            others: Vec::new(),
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
    let mut databases = rows
        .into_iter()
        .map(Database::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    for database in &mut databases {
        database.read_only = sqlx::query_scalar("SELECT read_only FROM databases WHERE id = ?")
            .bind(database.id)
            .fetch_one(pool)
            .await?;
        let others: Vec<(i64, String, String, bool, bool)> = sqlx::query_as(
            "SELECT id, db_user, password_hash, read_only, deleting
             FROM database_users WHERE database_id = ? ORDER BY id",
        )
        .bind(database.id)
        .fetch_all(pool)
        .await?;
        for (id, user, hash, read_only, deleting) in others {
            database.others.push(DbUser {
                id,
                user: DbName::parse(database.site_id, &user)?,
                verifier: DbVerifier::parse(database.engine(), &hash)?,
                read_only,
                deleting,
            });
        }
    }
    Ok(databases)
}

/// One user name is one account on the server: giving it out twice would let
/// the second change the first.
async fn require_free_user(
    connection: &mut sqlx::SqliteConnection,
    engine: &str,
    user: &str,
) -> Result<(), DbError> {
    let taken: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM databases WHERE engine = ?1 AND db_user = ?2)
              + (SELECT COUNT(*) FROM database_users u JOIN databases d ON d.id = u.database_id
                 WHERE d.engine = ?1 AND u.db_user = ?2)",
    )
    .bind(engine)
    .bind(user)
    .fetch_one(connection)
    .await?;
    if taken > 0 {
        return Err(DbError::Conflict);
    }
    Ok(())
}

/// Whether any site already has a database or a user by these names.
pub async fn database_names_taken(
    pool: &SqlitePool,
    name: &DbName,
    user: &DbName,
) -> Result<bool, DbError> {
    let taken: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM databases
                 WHERE engine = 'mariadb' AND (db_name = ?1 OR db_user = ?2))
              + (SELECT COUNT(*) FROM database_users WHERE db_user = ?2)",
    )
    .bind(name.as_str())
    .bind(user.as_str())
    .fetch_one(pool)
    .await?;
    Ok(taken > 0)
}

pub const MAX_USERS_PER_DATABASE: i64 = 10;

/// Returns the job id. MariaDB only: PostgreSQL gives a database one owner.
pub async fn add_database_user(
    pool: &SqlitePool,
    site: SiteId,
    database: i64,
    user: &DbName,
    verifier: &DbVerifier,
    read_only: bool,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    let users: Option<i64> = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM database_users WHERE database_id = d.id)
         FROM databases d
         WHERE d.id = ? AND d.site_id = ? AND d.engine = 'mariadb' AND d.status != 'deleting'",
    )
    .bind(database)
    .bind(site.get())
    .fetch_optional(&mut *tx)
    .await?;
    match users {
        None => return Err(DbError::NotFound),
        Some(count) if count + 1 >= MAX_USERS_PER_DATABASE => return Err(DbError::LimitExceeded),
        Some(_) => {}
    }
    require_free_user(&mut tx, "mariadb", user.as_str()).await?;
    sqlx::query(
        "INSERT INTO database_users (database_id, db_user, password_hash, read_only)
         VALUES (?, ?, ?, ?)",
    )
    .bind(database)
    .bind(user.as_str())
    .bind(verifier.as_str())
    .bind(read_only)
    .execute(&mut *tx)
    .await?;
    mark_pending(&mut tx, database).await?;
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok(job)
}

async fn mark_pending(
    connection: &mut sqlx::SqliteConnection,
    database: i64,
) -> Result<(), DbError> {
    sqlx::query("UPDATE databases SET status = 'pending' WHERE id = ? AND status != 'deleting'")
        .bind(database)
        .execute(connection)
        .await?;
    Ok(())
}

/// A change to one sign-in; `user` 0 is the database's own. `None` for the
/// verifier keeps the password. Returns the job id.
pub async fn set_database_user(
    pool: &SqlitePool,
    site: SiteId,
    database: i64,
    user: i64,
    verifier: Option<&DbVerifier>,
    read_only: bool,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    let sql = if user == 0 {
        "UPDATE databases SET password_hash = COALESCE(?1, password_hash), read_only = ?2
         WHERE id = ?3 AND ?4 = 0 AND site_id = ?5 AND status != 'deleting'"
    } else {
        "UPDATE database_users SET password_hash = COALESCE(?1, password_hash), read_only = ?2
         WHERE database_id = ?3 AND id = ?4 AND deleting = 0
           AND database_id IN (SELECT id FROM databases WHERE site_id = ?5 AND status != 'deleting')"
    };
    let changed = sqlx::query(sql)
        .bind(verifier.map(DbVerifier::as_str))
        .bind(read_only)
        .bind(database)
        .bind(user)
        .bind(site.get())
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    mark_pending(&mut tx, database).await?;
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok(job)
}

/// Returns the job id. The database's own user goes only with the database.
pub async fn request_database_user_removal(
    pool: &SqlitePool,
    site: SiteId,
    database: i64,
    user: i64,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncDatabases).await?;
    let changed = sqlx::query(
        "UPDATE database_users SET deleting = 1
         WHERE id = ? AND database_id = ?
           AND database_id IN (SELECT id FROM databases WHERE site_id = ?)",
    )
    .bind(user)
    .bind(database)
    .bind(site.get())
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    mark_pending(&mut tx, database).await?;
    let job = queue(&mut tx, site, JobKind::SyncDatabases).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn delete_database_user_row(pool: &SqlitePool, user: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM database_users WHERE id = ? AND deleting = 1")
        .bind(user)
        .execute(pool)
        .await?;
    Ok(())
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
    require_free_user(&mut tx, engine, user).await?;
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

/// 0 when the site runs no Memcached.
pub async fn memcached_mb(pool: &SqlitePool, site: SiteId) -> Result<u32, DbError> {
    let mb: i64 = sqlx::query_scalar("SELECT memcached_mb FROM sites WHERE id = ?")
        .bind(site.get())
        .fetch_optional(pool)
        .await?
        .ok_or(DbError::NotFound)?;
    Ok(u32::try_from(mb).unwrap_or(0))
}

/// `None` turns it off. Returns the job id.
pub async fn set_memcached(
    pool: &SqlitePool,
    site: SiteId,
    memory: Option<RedisMemory>,
) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, site, JobKind::SyncRedis).await?;
    sqlx::query("UPDATE sites SET memcached_mb = ? WHERE id = ?")
        .bind(memory.map_or(0, |memory| i64::from(memory.get())))
        .bind(site.get())
        .execute(&mut *tx)
        .await?;
    if memory.is_some() {
        require_budgets_of_site(&mut tx, site).await?;
    }
    // The same job brings both cache servers of the site in line.
    let job = queue(&mut tx, site, JobKind::SyncRedis).await?;
    tx.commit().await?;
    Ok(job)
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
