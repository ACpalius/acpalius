//! Whether the panel installed WordPress on a site.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use crate::validation::SiteId;

pub async fn installed(pool: &SqlitePool, site: SiteId) -> Result<bool, DbError> {
    let key = site.get();
    let found = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM site_wordpress WHERE site_id = ?"#,
        key
    )
    .fetch_one(pool)
    .await?;
    Ok(found > 0)
}

pub async fn mark_installed(pool: &SqlitePool, site: SiteId) -> Result<(), DbError> {
    let key = site.get();
    sqlx::query!(
        "INSERT OR IGNORE INTO site_wordpress (site_id) VALUES (?)",
        key
    )
    .execute(pool)
    .await?;
    Ok(())
}
