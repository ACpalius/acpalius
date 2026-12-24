//! The audit log: what people did in the panel.

use sqlx::sqlite::SqlitePool;

use super::DbError;

/// Older entries are dropped, so failed logins cannot fill the disk.
const KEPT: i64 = 10_000;
const MAX_TEXT: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub at: String,
    pub actor: String,
    pub action: String,
    pub detail: String,
    pub success: bool,
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

pub async fn record(
    pool: &SqlitePool,
    actor: &str,
    action: &str,
    detail: &str,
    success: bool,
) -> Result<(), DbError> {
    let (actor, detail) = (clip(actor), clip(detail));
    sqlx::query!(
        "INSERT INTO audit_log (actor, action, detail, success) VALUES (?, ?, ?, ?)",
        actor,
        action,
        detail,
        success
    )
    .execute(pool)
    .await?;
    // Failures and successes are counted apart: anyone can make failures, and
    // they must not push out the record of what was done.
    sqlx::query(
        "DELETE FROM audit_log WHERE success = ?1 AND id <=
             (SELECT id FROM audit_log WHERE success = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
    )
    .bind(success)
    .bind(KEPT)
    .execute(pool)
    .await?;
    Ok(())
}

/// Newest first.
pub async fn latest(pool: &SqlitePool, limit: i64) -> Result<Vec<Entry>, DbError> {
    Ok(sqlx::query_as!(
        Entry,
        r#"SELECT id, at, actor, action, detail, success AS "success: bool"
           FROM audit_log ORDER BY id DESC LIMIT ?"#,
        limit
    )
    .fetch_all(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn entries_come_newest_first_and_long_texts_are_cut() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("state.db"))
            .await
            .unwrap();
        record(&pool, "root", "login", "", true).await.unwrap();
        record(
            &pool,
            "root",
            "hostname",
            &"x".repeat(MAX_TEXT + 100),
            false,
        )
        .await
        .unwrap();
        let entries = latest(&pool, 10).await.unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].action, "hostname");
        assert_eq!(entries[0].detail.len(), MAX_TEXT);
        assert!(!entries[0].success);
        assert!(entries[1].success);
    }
}
