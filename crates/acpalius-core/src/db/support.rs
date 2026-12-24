//! Sessions somebody else opens on an account's behalf.

use sqlx::SqlitePool;

use super::DbError;

pub async fn set_actor(
    pool: &SqlitePool,
    token_hash: &str,
    actor: &str,
    origin_token: &str,
) -> Result<(), DbError> {
    sqlx::query("UPDATE sessions SET actor = ?, origin_token = ? WHERE token_hash = ?")
        .bind(actor)
        .bind(origin_token)
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

/// The session this one was opened from; empty for any other.
pub async fn origin(pool: &SqlitePool, token_hash: &str) -> Result<String, DbError> {
    let origin: Option<String> =
        sqlx::query_scalar("SELECT origin_token FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .fetch_optional(pool)
            .await?;
    Ok(origin.unwrap_or_default())
}

/// Empty when the account is used by its owner.
pub async fn actor(pool: &SqlitePool, token_hash: &str) -> Result<String, DbError> {
    let actor: Option<String> =
        sqlx::query_scalar("SELECT actor FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .fetch_optional(pool)
            .await?;
    Ok(actor.unwrap_or_default())
}

pub async fn create_link(
    pool: &SqlitePool,
    token_hash: &str,
    user_id: i64,
    ip: &str,
    expires_at: i64,
    api_key_id: Option<i64>,
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO support_links (token_hash, user_id, ip, expires_at, api_key_id) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(token_hash)
    .bind(user_id)
    .bind(ip)
    .bind(expires_at)
    .bind(api_key_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The one site manager of the site, never an administrator. A `Conflict`
/// when a link into that account would reach more than this site: the site has
/// several managers, or the manager has other sites or a role.
pub async fn manager_of(pool: &SqlitePool, site: i64) -> Result<Option<i64>, DbError> {
    let managers: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT users.id,
                (SELECT COUNT(*) FROM user_sites o WHERE o.user_id = users.id AND o.site_id != ?1)
                + (SELECT COUNT(*) FROM user_roles r WHERE r.user_id = users.id)
         FROM user_sites JOIN users ON users.id = user_sites.user_id
         WHERE user_sites.site_id = ?1 AND users.role = 'site_manager'
         LIMIT 2",
    )
    .bind(site)
    .fetch_all(pool)
    .await?;
    match managers.as_slice() {
        [] => Ok(None),
        [(id, 0)] => Ok(Some(*id)),
        _ => Err(DbError::Conflict),
    }
}

/// Remembers which API key a session was opened through.
pub async fn set_session_key(
    pool: &SqlitePool,
    token_hash: &str,
    api_key_id: i64,
) -> Result<(), DbError> {
    sqlx::query("UPDATE sessions SET api_key_id = ? WHERE token_hash = ?")
        .bind(api_key_id)
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

/// Spends a link and answers whose account it opens, and the API key that made
/// it, if one did.
pub async fn take_link(
    pool: &SqlitePool,
    token_hash: &str,
    ip: &str,
    now: i64,
) -> Result<Option<(i64, Option<i64>)>, DbError> {
    Ok(sqlx::query_as(
        "DELETE FROM support_links
         WHERE token_hash = ? AND expires_at > ? AND (ip = '' OR ip = ?)
         RETURNING user_id, api_key_id",
    )
    .bind(token_hash)
    .bind(now)
    .bind(ip)
    .fetch_optional(pool)
    .await?)
}
