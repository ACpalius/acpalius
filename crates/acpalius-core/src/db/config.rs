//! Settings of a site beyond its cage, and of the server. As in [`super::panel`],
//! every change the daemon has to act on is recorded together with its job.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use super::access::{self, Access};
use super::panel::{ensure_site_accepts, queue};
use crate::models::{Framework, JobKind, PhpVersion};
use crate::php::{PhpSettings, PhpValues, WebRoot};
use crate::validation::{CacheExclusions, SiteId};

/// What the vhost and the pool are built from, besides the site itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteConfig {
    pub web_root: WebRoot,
    pub php: PhpSettings,
    /// An edited vhost. Checked by [`crate::vhost::validate`] where it is used,
    /// which needs the server's paths.
    pub vhost: Option<String>,
    /// Basic Auth and IP rules.
    pub access: Access,
    /// What Varnish never keeps, when the site uses it.
    pub cache_exclusions: CacheExclusions,
    /// Present when the site has a certificate installed.
    pub tls: Option<TlsSettings>,
}

/// How the vhost uses the certificate of its site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsSettings {
    pub force_https: bool,
}

fn number(value: i64) -> u32 {
    // Out of range either way, so the check that follows refuses it.
    u32::try_from(value).unwrap_or(0)
}

/// Stored values are validated again: the web process can write this file.
pub async fn site_config(pool: &SqlitePool, id: SiteId) -> Result<SiteConfig, DbError> {
    let key = id.get();
    let row = sqlx::query!(
        r#"SELECT COALESCE(NULLIF(template, ''), framework) AS "framework!: String", root_dir, php_memory_limit_mb, php_max_execution_time,
                php_max_input_time, php_max_input_vars, php_post_max_size_mb,
                php_upload_max_filesize_mb, php_directives, vhost_custom
         FROM sites WHERE id = ?"#,
        key
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound)?;
    let web_root = match &row.root_dir {
        Some(path) => WebRoot::parse(path)?,
        None => WebRoot::default_for(Framework::parse(&row.framework)?),
    };
    let values = PhpValues {
        memory_limit_mb: number(row.php_memory_limit_mb),
        max_execution_time: number(row.php_max_execution_time),
        max_input_time: number(row.php_max_input_time),
        max_input_vars: number(row.php_max_input_vars),
        post_max_size_mb: number(row.php_post_max_size_mb),
        upload_max_filesize_mb: number(row.php_upload_max_filesize_mb),
    };
    Ok(SiteConfig {
        web_root,
        php: PhpSettings::new(values, &row.php_directives)?,
        vhost: row.vhost_custom,
        access: access::access(pool, id).await?,
        cache_exclusions: access::cache_exclusions(pool, id).await?,
        tls: sqlx::query_scalar!(
            r#"SELECT force_https AS "force_https!: bool" FROM site_certificates WHERE site_id = ?"#,
            key
        )
        .fetch_optional(pool)
        .await?
        .map(|force_https| TlsSettings { force_https }),
    })
}

pub async fn set_web_root(pool: &SqlitePool, id: SiteId, root: &WebRoot) -> Result<i64, DbError> {
    let (key, path) = (id.get(), root.as_str());
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!("UPDATE sites SET root_dir = ? WHERE id = ?", path, key)
        .execute(&mut *tx)
        .await?;
    let job = queue(&mut tx, id, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn set_php(
    pool: &SqlitePool,
    id: SiteId,
    version: PhpVersion,
    settings: &PhpSettings,
) -> Result<i64, DbError> {
    let key = id.get();
    let version = version.as_str();
    let values = settings.values();
    let directives = settings.directives().text();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!(
        "UPDATE sites SET php_version = ?, php_memory_limit_mb = ?,
             php_max_execution_time = ?, php_max_input_time = ?, php_max_input_vars = ?,
             php_post_max_size_mb = ?, php_upload_max_filesize_mb = ?, php_directives = ?
         WHERE id = ?",
        version,
        values.memory_limit_mb,
        values.max_execution_time,
        values.max_input_time,
        values.max_input_vars,
        values.post_max_size_mb,
        values.upload_max_filesize_mb,
        directives,
        key
    )
    .execute(&mut *tx)
    .await?;
    let job = queue(&mut tx, id, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

/// `None` goes back to the generated vhost.
pub async fn set_vhost(pool: &SqlitePool, id: SiteId, vhost: Option<&str>) -> Result<i64, DbError> {
    let key = id.get();
    let mut tx = pool.begin().await?;
    ensure_site_accepts(&mut tx, id, JobKind::ApplySite).await?;
    sqlx::query!("UPDATE sites SET vhost_custom = ? WHERE id = ?", vhost, key)
        .execute(&mut *tx)
        .await?;
    let job = queue(&mut tx, id, JobKind::ApplySite).await?;
    tx.commit().await?;
    Ok(job)
}

pub async fn setting(pool: &SqlitePool, name: &str) -> Result<Option<String>, DbError> {
    Ok(
        sqlx::query_scalar!("SELECT value FROM settings WHERE name = ?", name)
            .fetch_optional(pool)
            .await?,
    )
}

/// An empty value removes the setting.
pub async fn set_setting(pool: &SqlitePool, name: &str, value: &str) -> Result<(), DbError> {
    if value.is_empty() {
        sqlx::query!("DELETE FROM settings WHERE name = ?", name)
            .execute(pool)
            .await?;
    } else {
        sqlx::query!(
            "INSERT INTO settings (name, value) VALUES (?, ?)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            name,
            value
        )
        .execute(pool)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
