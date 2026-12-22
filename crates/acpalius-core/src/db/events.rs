//! What the daemon saw happen, and which of it still waits to be read.

use sqlx::sqlite::SqlitePool;

use super::DbError;

/// Older events are dropped, so a flapping service cannot fill the disk.
const KEPT: i64 = 5_000;
const MAX_TEXT: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: i64,
    pub at: String,
    pub severity: String,
    pub source: String,
    pub message: String,
    /// It rang the bell and nobody has read it yet.
    pub unread: bool,
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT).collect()
}

/// Notes an event. With `ring` it also counts towards the bell.
pub async fn record(
    pool: &SqlitePool,
    severity: Severity,
    source: &str,
    message: &str,
    ring: bool,
) -> Result<(), DbError> {
    let (severity, source, message) = (severity.as_str(), clip(source), clip(message));
    let mut tx = pool.begin().await?;
    let id = sqlx::query!(
        "INSERT INTO events (severity, source, message) VALUES (?, ?, ?)",
        severity,
        source,
        message
    )
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    if ring {
        sqlx::query!("INSERT INTO notifications (event_id) VALUES (?)", id)
            .execute(&mut *tx)
            .await?;
    }
    let cutoff = id - KEPT;
    sqlx::query!("DELETE FROM events WHERE id <= ?", cutoff)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Newest first.
pub async fn latest(pool: &SqlitePool, limit: i64) -> Result<Vec<Event>, DbError> {
    Ok(sqlx::query_as!(
        Event,
        r#"SELECT e.id, e.at, e.severity, e.source, e.message,
                  EXISTS(SELECT 1 FROM notifications n
                         WHERE n.event_id = e.id AND n.read_at IS NULL) AS "unread!: bool"
           FROM events e ORDER BY e.id DESC LIMIT ?"#,
        limit
    )
    .fetch_all(pool)
    .await?)
}

pub async fn unread(pool: &SqlitePool) -> Result<i64, DbError> {
    Ok(
        sqlx::query_scalar!("SELECT COUNT(*) FROM notifications WHERE read_at IS NULL")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn mark_all_read(pool: &SqlitePool) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE notifications SET read_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE read_at IS NULL"
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_ringing_events_count_until_they_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("state.db"))
            .await
            .unwrap();
        record(&pool, Severity::Info, "openresty", "quiet", false)
            .await
            .unwrap();
        record(
            &pool,
            Severity::Critical,
            "openresty",
            &"x".repeat(MAX_TEXT + 100),
            true,
        )
        .await
        .unwrap();
        assert_eq!(unread(&pool).await.unwrap(), 1);
        let events = latest(&pool, 10).await.unwrap();
        assert_eq!(events[0].severity, "critical");
        assert_eq!(events[0].message.len(), MAX_TEXT);
        assert!(events[0].unread);
        assert!(!events[1].unread);

        mark_all_read(&pool).await.unwrap();
        assert_eq!(unread(&pool).await.unwrap(), 0);
        assert!(!latest(&pool, 10).await.unwrap()[0].unread);
    }
}

/// Marks the warning of `event_id`, and every earlier one that says the same
/// from the same source, as solved. A later one is a new problem and shows as such.
pub async fn resolve(pool: &SqlitePool, event_id: i64) -> Result<(), DbError> {
    use sqlx::Row;
    let Some(row) = sqlx::query("SELECT source, message FROM events WHERE id = ?")
        .bind(event_id)
        .fetch_optional(pool)
        .await?
    else {
        return Err(DbError::NotFound);
    };
    let (source, message): (String, String) = (row.get("source"), row.get("message"));
    let newest: i64 =
        sqlx::query_scalar("SELECT MAX(id) FROM events WHERE source = ? AND message = ?")
            .bind(&source)
            .bind(&message)
            .fetch_one(pool)
            .await?;
    sqlx::query(
        "INSERT INTO event_resolved (source, message, up_to_id) VALUES (?, ?, ?)
         ON CONFLICT (source, message) DO UPDATE SET up_to_id = excluded.up_to_id",
    )
    .bind(&source)
    .bind(&message)
    .bind(newest)
    .execute(pool)
    .await?;
    Ok(())
}

/// For each (source, message) the newest event id that was marked as solved.
pub async fn resolved(
    pool: &SqlitePool,
) -> Result<std::collections::HashMap<(String, String), i64>, DbError> {
    use sqlx::Row;
    Ok(
        sqlx::query("SELECT source, message, up_to_id FROM event_resolved")
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|row| ((row.get("source"), row.get("message")), row.get("up_to_id")))
            .collect(),
    )
}
