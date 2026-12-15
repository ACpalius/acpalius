//! The Cloudflare token of each panel account. Only the daemon writes the
//! sealed token; the web process reads whether one is there and its hint.

use sqlx::sqlite::SqlitePool;

use super::DbError;

/// What a page may show of a connected account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudflareAccount {
    /// The last characters of the token, to tell tokens apart.
    pub hint: String,
    pub verified_at: String,
}

pub async fn account(
    pool: &SqlitePool,
    user_id: i64,
) -> Result<Option<CloudflareAccount>, DbError> {
    Ok(sqlx::query_as!(
        CloudflareAccount,
        "SELECT hint, verified_at FROM cloudflare_accounts WHERE user_id = ?",
        user_id
    )
    .fetch_optional(pool)
    .await?)
}

/// The sealed token, for the daemon to open. Nothing else reads it.
pub async fn sealed_token(pool: &SqlitePool, user_id: i64) -> Result<Option<String>, DbError> {
    Ok(sqlx::query_scalar!(
        "SELECT token_enc FROM cloudflare_accounts WHERE user_id = ?",
        user_id
    )
    .fetch_optional(pool)
    .await?)
}

pub async fn save(
    pool: &SqlitePool,
    user_id: i64,
    sealed: &str,
    hint: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        "INSERT INTO cloudflare_accounts (user_id, token_enc, hint) VALUES (?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET
             token_enc = excluded.token_enc,
             hint = excluded.hint,
             verified_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
        user_id,
        sealed,
        hint
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove(pool: &SqlitePool, user_id: i64) -> Result<(), DbError> {
    sqlx::query!("DELETE FROM cloudflare_accounts WHERE user_id = ?", user_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{accounts, connect};
    use crate::validation::Username;

    async fn open() -> (tempfile::TempDir, SqlitePool, i64, i64) {
        let dir = tempfile::tempdir().unwrap();
        let pool = connect(&dir.path().join("state.db")).await.unwrap();
        let mut ids = Vec::new();
        for name in ["alice", "bobby"] {
            let name = Username::parse(name).unwrap();
            ids.push(accounts::create_user(&pool, &name, "hash").await.unwrap());
        }
        (dir, pool, ids[0], ids[1])
    }

    #[tokio::test]
    async fn each_account_has_its_own_token() {
        let (_dir, pool, a, b) = open().await;
        assert_eq!(account(&pool, a).await.unwrap(), None);
        save(&pool, a, "sealed-a", "1234").await.unwrap();
        assert_eq!(account(&pool, a).await.unwrap().unwrap().hint, "1234");
        assert_eq!(account(&pool, b).await.unwrap(), None);
        assert_eq!(sealed_token(&pool, b).await.unwrap(), None);
        save(&pool, b, "sealed-b", "9999").await.unwrap();
        save(&pool, a, "sealed-a2", "5678").await.unwrap();
        assert_eq!(
            sealed_token(&pool, a).await.unwrap().as_deref(),
            Some("sealed-a2")
        );
        assert_eq!(
            sealed_token(&pool, b).await.unwrap().as_deref(),
            Some("sealed-b")
        );
        remove(&pool, a).await.unwrap();
        assert_eq!(account(&pool, a).await.unwrap(), None);
        assert!(account(&pool, b).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_removed_account_takes_its_token_with_it() {
        let (_dir, pool, a, _) = open().await;
        save(&pool, a, "sealed", "1234").await.unwrap();
        accounts::delete_user(&pool, a).await.unwrap();
        assert_eq!(sealed_token(&pool, a).await.unwrap(), None);
    }

    #[tokio::test]
    async fn the_token_of_an_unknown_account_is_refused() {
        let (_dir, pool, _, _) = open().await;
        assert!(save(&pool, 99, "sealed", "1234").await.is_err());
    }
}
