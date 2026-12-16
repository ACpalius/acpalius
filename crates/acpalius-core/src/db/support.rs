//! Sessions somebody else opens on an account's behalf.

use sqlx::SqlitePool;

use super::DbError;

pub async fn set_actor(pool: &SqlitePool, token_hash: &str, actor: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE sessions SET actor = ? WHERE token_hash = ?")
        .bind(actor)
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

/// Empty when the account is used by its owner.
pub async fn actor(pool: &SqlitePool, token_hash: &str) -> Result<String, DbError> {
    let actor: Option<String> = sqlx::query_scalar("SELECT actor FROM sessions WHERE token_hash = ?")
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
) -> Result<(), DbError> {
    sqlx::query("INSERT INTO support_links (token_hash, user_id, ip, expires_at) VALUES (?, ?, ?, ?)")
        .bind(token_hash)
        .bind(user_id)
        .bind(ip)
        .bind(expires_at)
        .execute(pool)
        .await?;
    Ok(())
}

/// Spends a link and answers whose account it opens.
pub async fn take_link(
    pool: &SqlitePool,
    token_hash: &str,
    ip: &str,
    now: i64,
) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar(
        "DELETE FROM support_links
         WHERE token_hash = ? AND expires_at > ? AND (ip = '' OR ip = ?)
         RETURNING user_id",
    )
    .bind(token_hash)
    .bind(now)
    .bind(ip)
    .fetch_optional(pool)
    .await?)
}
