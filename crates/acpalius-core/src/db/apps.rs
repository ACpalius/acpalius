//! Which application the panel put on a site.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use crate::apps::App;
use crate::validation::SiteId;

pub async fn installed(pool: &SqlitePool, site: SiteId) -> Result<Option<App>, DbError> {
    let name: Option<String> = sqlx::query_scalar("SELECT app FROM site_apps WHERE site_id = ?")
        .bind(site.get())
        .fetch_optional(pool)
        .await?;
    Ok(name.as_deref().and_then(App::parse))
}

/// Remembers the application and serves its web folder with the vhost that
/// fits it, in one transaction.
pub async fn mark_installed(pool: &SqlitePool, site: SiteId, app: App) -> Result<(), DbError> {
    let framework = match app {
        App::Laravel => "laravel",
        App::Symfony => "symfony",
        App::Joomla | App::Drupal => "generic",
    };
    let mut transaction = pool.begin().await?;
    sqlx::query("INSERT OR REPLACE INTO site_apps (site_id, app) VALUES (?, ?)")
        .bind(site.get())
        .bind(app.name())
        .execute(&mut *transaction)
        .await?;
    sqlx::query("UPDATE sites SET framework = ?, template = '' WHERE id = ?")
        .bind(framework)
        .bind(site.get())
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}
