//! Panel accounts, browser sessions and API keys.

use std::net::IpAddr;

use sqlx::sqlite::SqlitePool;

use super::{DbError, conflict_on_duplicate};
use crate::models::ApiScope;
use crate::validation::{Label, Username, ValidationError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub username: Username,
    pub password_hash: String,
    /// `None` means two-factor login is off.
    pub totp_secret: Option<String>,
    /// Shown to the user, waiting for a first code.
    pub totp_pending: Option<String>,
    pub totp_last_step: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub username: Username,
    pub csrf_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: i64,
    pub name: Label,
    pub scope: ApiScope,
    /// Empty means any address.
    pub allowed_ips: Vec<IpAddr>,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

pub async fn create_user(
    pool: &SqlitePool,
    username: &Username,
    password_hash: &str,
) -> Result<i64, DbError> {
    let username = username.as_str();
    let result = sqlx::query!(
        "INSERT INTO users (username, password_hash, totp_secret) VALUES (?, ?, '')",
        username,
        password_hash
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(result.last_insert_rowid())
}

pub async fn find_user(pool: &SqlitePool, username: &str) -> Result<Option<User>, DbError> {
    let row = sqlx::query!(
        r#"SELECT id AS "id!", username, password_hash, totp_secret, totp_pending,
                  totp_last_step
           FROM users WHERE username = ?"#,
        username
    )
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(User {
            id: row.id,
            username: Username::parse(&row.username)?,
            password_hash: row.password_hash,
            totp_secret: Some(row.totp_secret).filter(|secret| !secret.is_empty()),
            totp_pending: Some(row.totp_pending).filter(|secret| !secret.is_empty()),
            totp_last_step: row.totp_last_step,
        })
    })
    .transpose()
}

/// A panel account as the Users page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub username: Username,
    pub two_factor: bool,
    pub created_at: String,
}

pub async fn list_users(pool: &SqlitePool) -> Result<Vec<Account>, DbError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!", username, totp_secret != '' AS "two_factor!: bool", created_at
           FROM users ORDER BY username"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Account {
                id: row.id,
                username: Username::parse(&row.username)?,
                two_factor: row.two_factor,
                created_at: row.created_at,
            })
        })
        .collect()
}

/// Removes an account and its sessions. The last one stays, so the panel can
/// always be entered.
pub async fn delete_user(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let result = sqlx::query!(
        "DELETE FROM users WHERE id = ? AND (SELECT COUNT(*) FROM users) > 1",
        id
    )
    .execute(pool)
    .await?;
    if result.rows_affected() == 1 {
        return Ok(());
    }
    let exists = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!: i64" FROM users WHERE id = ?"#,
        id
    )
    .fetch_one(pool)
    .await?;
    Err(if exists == 0 {
        DbError::NotFound
    } else {
        DbError::Conflict
    })
}

/// A new password ends every session of the account but `keep_token_hash`.
pub async fn set_password(
    pool: &SqlitePool,
    user_id: i64,
    password_hash: &str,
    keep_token_hash: &str,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET password_hash = ? WHERE id = ?",
        password_hash,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = ? AND token_hash != ?",
        user_id,
        keep_token_hash
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Records a used TOTP time step. `false` means it, or a later one, was
/// already used.
pub async fn accept_totp_step(pool: &SqlitePool, user_id: i64, step: u64) -> Result<bool, DbError> {
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    let result = sqlx::query!(
        "UPDATE users SET totp_last_step = ? WHERE id = ? AND totp_last_step < ?",
        step,
        user_id,
        step
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// Keeps a new secret aside until a code proves the user's app has it.
pub async fn set_pending_totp(
    pool: &SqlitePool,
    user_id: i64,
    secret: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE users SET totp_pending = ? WHERE id = ?",
        secret,
        user_id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Turns two-factor login on with the pending secret. `step` is the confirming
/// code's time step. Every session but `keep_token_hash` ends.
pub async fn enable_totp(
    pool: &SqlitePool,
    user_id: i64,
    step: u64,
    keep_token_hash: &str,
) -> Result<(), DbError> {
    let step = i64::try_from(step).unwrap_or(i64::MAX);
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET totp_secret = totp_pending, totp_pending = '', totp_last_step = ?
         WHERE id = ? AND totp_pending != ''",
        step,
        user_id
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = ? AND token_hash != ?",
        user_id,
        keep_token_hash
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn disable_totp(pool: &SqlitePool, user_id: i64) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE users SET totp_secret = '', totp_pending = '', totp_last_step = 0 WHERE id = ?",
        user_id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Recovery for a lost authenticator: two-factor login off, sessions ended.
pub async fn reset_totp(pool: &SqlitePool, username: &Username) -> Result<(), DbError> {
    let username = username.as_str();
    let mut tx = pool.begin().await?;
    let changed = sqlx::query!(
        "UPDATE users SET totp_secret = '', totp_pending = '', totp_last_step = 0
         WHERE username = ?",
        username
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(DbError::NotFound);
    }
    sqlx::query!(
        "DELETE FROM sessions WHERE user_id = (SELECT id FROM users WHERE username = ?)",
        username
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Stores a session valid for `ttl` seconds and drops the expired ones.
pub async fn create_session(
    pool: &SqlitePool,
    user_id: i64,
    token_hash: &str,
    csrf_token: &str,
    now: i64,
    ttl: i64,
) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM sessions WHERE expires_at <= ?", now)
        .execute(pool)
        .await?;
    let expires_at = now.saturating_add(ttl);
    sqlx::query!(
        "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at) VALUES (?, ?, ?, ?)",
        token_hash,
        user_id,
        csrf_token,
        expires_at
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn find_session(
    pool: &SqlitePool,
    token_hash: &str,
    now: i64,
) -> Result<Option<Session>, DbError> {
    let row = sqlx::query!(
        "SELECT users.username, sessions.csrf_token
         FROM sessions JOIN users ON users.id = sessions.user_id
         WHERE sessions.token_hash = ? AND sessions.expires_at > ?",
        token_hash,
        now
    )
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(Session {
            username: Username::parse(&row.username)?,
            csrf_token: row.csrf_token,
        })
    })
    .transpose()
}

pub async fn delete_session(pool: &SqlitePool, token_hash: &str) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM sessions WHERE token_hash = ?", token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

struct ApiKeyRow {
    id: i64,
    name: String,
    scopes: String,
    allowed_ips: String,
    created_at: String,
    last_used_at: Option<String>,
}

impl TryFrom<ApiKeyRow> for ApiKey {
    type Error = DbError;

    fn try_from(row: ApiKeyRow) -> Result<Self, Self::Error> {
        // A damaged list must fail, never widen to "any address".
        let allowed_ips = row
            .allowed_ips
            .split_whitespace()
            .map(|ip| {
                ip.parse()
                    .map_err(|_| ValidationError::Unsupported("allowed_ips"))
            })
            .collect::<Result<_, _>>()?;
        Ok(ApiKey {
            id: row.id,
            name: Label::parse(&row.name)?,
            scope: ApiScope::parse(&row.scopes)?,
            allowed_ips,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        })
    }
}

pub async fn create_api_key(
    pool: &SqlitePool,
    name: &Label,
    key_hash: &str,
    scope: ApiScope,
    allowed_ips: &[IpAddr],
) -> Result<i64, DbError> {
    let name = name.as_str();
    let scope = scope.as_str();
    let ips = allowed_ips
        .iter()
        .map(IpAddr::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    let result = sqlx::query!(
        "INSERT INTO api_keys (name, key_hash, scopes, allowed_ips) VALUES (?, ?, ?, ?)",
        name,
        key_hash,
        scope,
        ips
    )
    .execute(pool)
    .await
    .map_err(conflict_on_duplicate)?;
    Ok(result.last_insert_rowid())
}

pub async fn find_api_key(pool: &SqlitePool, key_hash: &str) -> Result<Option<ApiKey>, DbError> {
    let row = sqlx::query_as!(
        ApiKeyRow,
        r#"SELECT id AS "id!", name, scopes, allowed_ips, created_at, last_used_at
           FROM api_keys WHERE key_hash = ?"#,
        key_hash
    )
    .fetch_optional(pool)
    .await?;
    row.map(ApiKey::try_from).transpose()
}

pub async fn list_api_keys(pool: &SqlitePool) -> Result<Vec<ApiKey>, DbError> {
    let rows = sqlx::query_as!(
        ApiKeyRow,
        r#"SELECT id AS "id!", name, scopes, allowed_ips, created_at, last_used_at
           FROM api_keys ORDER BY id"#
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(ApiKey::try_from).collect()
}

pub async fn touch_api_key(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE api_keys SET last_used_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE id = ?",
        id
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_api_key(pool: &SqlitePool, id: i64) -> Result<(), DbError> {
    let result = sqlx::query!("DELETE FROM api_keys WHERE id = ?", id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 1 {
        Ok(())
    } else {
        Err(DbError::NotFound)
    }
}

#[cfg(test)]
mod tests;
