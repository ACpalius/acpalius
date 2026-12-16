//! The passkeys of panel accounts.

use sqlx::{Row, SqlitePool};

use super::DbError;

pub struct Passkey {
    pub id: i64,
    pub name: String,
    pub created_at: String,
}

/// What a sign-in with a passkey needs to know about its owner.
pub struct PasskeyOwner {
    pub user_id: i64,
    pub username: String,
    pub password_hash: String,
    /// The `SubjectPublicKeyInfo` the browser reported.
    pub public_key: Vec<u8>,
}

/// `Conflict` when that authenticator is already registered.
pub async fn add(
    pool: &SqlitePool,
    user_id: i64,
    name: &str,
    credential_id: &str,
    public_key: &[u8],
) -> Result<(), DbError> {
    let added = sqlx::query(
        "INSERT OR IGNORE INTO passkeys (user_id, name, credential_id, public_key)
         VALUES (?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(name)
    .bind(credential_id)
    .bind(public_key)
    .execute(pool)
    .await?;
    match added.rows_affected() {
        1 => Ok(()),
        _ => Err(DbError::Conflict),
    }
}

pub async fn list(pool: &SqlitePool, user_id: i64) -> Result<Vec<Passkey>, DbError> {
    let rows =
        sqlx::query("SELECT id, name, created_at FROM passkeys WHERE user_id = ? ORDER BY id")
            .bind(user_id)
            .fetch_all(pool)
            .await?;
    rows.iter()
        .map(|row| {
            Ok(Passkey {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect()
}

pub async fn delete(pool: &SqlitePool, user_id: i64, id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM passkeys WHERE user_id = ? AND id = ?")
        .bind(user_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn owner(
    pool: &SqlitePool,
    credential_id: &str,
) -> Result<Option<PasskeyOwner>, DbError> {
    let row = sqlx::query(
        "SELECT u.id AS user_id, u.username, u.password_hash, p.public_key
         FROM passkeys p JOIN users u ON u.id = p.user_id WHERE p.credential_id = ?",
    )
    .bind(credential_id)
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        Ok(PasskeyOwner {
            user_id: row.try_get("user_id")?,
            username: row.try_get("username")?,
            password_hash: row.try_get("password_hash")?,
            public_key: row.try_get("public_key")?,
        })
    })
    .transpose()
}
