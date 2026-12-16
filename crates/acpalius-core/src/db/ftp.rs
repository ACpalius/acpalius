//! FTP accounts. The web process writes them and queues the daemon's work;
//! the daemon rebuilds the FTP server's password file from all of them.

use sqlx::sqlite::SqlitePool;

use super::{DbError, conflict_on_duplicate, panel};
use crate::ftp::{FtpFolder, FtpHash, FtpName, MAX_ACCOUNTS_PER_SITE};
use crate::models::{JobKind, SiteStatus};
use crate::validation::{DomainName, SiteId, SiteUser};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpAccount {
    pub id: i64,
    pub site_id: SiteId,
    pub name: FtpName,
    pub folder: FtpFolder,
    pub hash: FtpHash,
    pub enabled: bool,
}

/// An account with what the daemon needs to place it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAccount {
    pub account: FtpAccount,
    pub site_user: SiteUser,
    pub domain: DomainName,
    pub site_status: SiteStatus,
}

struct Row {
    id: i64,
    site_id: i64,
    name: String,
    folder: String,
    password_hash: String,
    enabled: bool,
}

/// Checked again on the way out: the web process can write this file, and
/// these values end up in a file read by a root-owned server.
fn account(row: Row, site_user: &SiteUser) -> Result<FtpAccount, DbError> {
    Ok(FtpAccount {
        id: row.id,
        site_id: SiteId::new(row.site_id)?,
        name: FtpName::parse(site_user, &row.name)?,
        folder: FtpFolder::parse(&row.folder)?,
        hash: FtpHash::parse(&row.password_hash)?,
        enabled: row.enabled,
    })
}

/// The accounts of a site, oldest first.
pub async fn list(
    pool: &SqlitePool,
    site: SiteId,
    site_user: &SiteUser,
) -> Result<Vec<FtpAccount>, DbError> {
    let key = site.get();
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT id AS "id!", site_id, name, folder, password_hash,
                  enabled AS "enabled!: bool"
           FROM site_ftp_accounts WHERE site_id = ? ORDER BY id"#,
        key
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| account(row, site_user))
        .collect()
}

/// Every account of every site that is set up, for the daemon.
pub async fn list_all(pool: &SqlitePool) -> Result<Vec<ServerAccount>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT f.id AS "id!", f.site_id, f.name, f.folder, f.password_hash,
                  f.enabled AS "enabled!: bool", s.site_user, s.domain, s.status
           FROM site_ftp_accounts f JOIN sites s ON s.id = f.site_id
           ORDER BY f.id"#
    )
    .fetch_all(pool)
    .await?;
    let mut accounts = Vec::with_capacity(rows.len());
    for row in rows {
        let site_user = SiteUser::parse(row.site_user.as_deref().unwrap_or_default())?;
        let domain = DomainName::parse(&row.domain)?;
        let site_status = SiteStatus::parse(&row.status)?;
        let found = Row {
            id: row.id,
            site_id: row.site_id,
            name: row.name,
            folder: row.folder,
            password_hash: row.password_hash,
            enabled: row.enabled,
        };
        accounts.push(ServerAccount {
            account: account(found, &site_user)?,
            site_user,
            domain,
            site_status,
        });
    }
    Ok(accounts)
}

/// Adds an account and queues the daemon's work. Refused once the site has
/// [`MAX_ACCOUNTS_PER_SITE`], and while the site is not set up. A name that is
/// taken is a conflict.
pub async fn create(
    pool: &SqlitePool,
    site: SiteId,
    name: &FtpName,
    folder: &FtpFolder,
    hash: &FtpHash,
) -> Result<i64, DbError> {
    let key = site.get();
    let (name, folder, hash) = (name.as_str(), folder.as_str(), hash.as_str());
    let mut tx = pool.begin().await?;
    // Writing first takes the write lock, so the checks cannot go stale.
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncFtp).await?;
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
        r#"SELECT COUNT(*) AS "count!: i64" FROM site_ftp_accounts WHERE site_id = ?"#,
        key
    )
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_ACCOUNTS_PER_SITE {
        return Err(DbError::LimitExceeded);
    }
    let id = sqlx::query_scalar!(
        r#"INSERT INTO site_ftp_accounts (site_id, name, folder, password_hash)
           VALUES (?, ?, ?, ?) RETURNING id AS "id!: i64""#,
        key,
        name,
        folder,
        hash
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(conflict_on_duplicate)?;
    panel::queue(&mut tx, site, JobKind::SyncFtp).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn set_hash(
    pool: &SqlitePool,
    site: SiteId,
    id: i64,
    hash: &FtpHash,
) -> Result<(), DbError> {
    change(
        pool,
        site,
        id,
        sqlx::query("UPDATE site_ftp_accounts SET password_hash = ? WHERE id = ? AND site_id = ?")
            .bind(hash.as_str().to_owned()),
    )
    .await
}

pub async fn set_enabled(
    pool: &SqlitePool,
    site: SiteId,
    id: i64,
    enabled: bool,
) -> Result<(), DbError> {
    change(
        pool,
        site,
        id,
        sqlx::query("UPDATE site_ftp_accounts SET enabled = ? WHERE id = ? AND site_id = ?")
            .bind(enabled),
    )
    .await
}

pub async fn delete(pool: &SqlitePool, site: SiteId, id: i64) -> Result<(), DbError> {
    change(
        pool,
        site,
        id,
        sqlx::query("DELETE FROM site_ftp_accounts WHERE id = ? AND site_id = ?"),
    )
    .await
}

/// Runs one statement of `(…, id, site_id)` and queues the daemon.
async fn change<'q>(
    pool: &SqlitePool,
    site: SiteId,
    id: i64,
    statement: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    panel::ensure_site_accepts(&mut tx, site, JobKind::SyncFtp).await?;
    // A delete takes `(id, site)` only; the others take their value first,
    // already bound.
    let done = statement
        .bind(id)
        .bind(site.get())
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    panel::queue(&mut tx, site, JobKind::SyncFtp).await?;
    tx.commit().await?;
    Ok(())
}
