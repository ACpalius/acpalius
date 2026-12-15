//! Persisted monthly transfer counters and OpenResty log cursors.

use super::{DbError, SqlitePool};
use crate::validation::SiteId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficUsageState {
    pub month: String,
    pub bytes_used: i64,
    pub log_offset: i64,
    pub log_identity: String,
}

pub async fn current_month(pool: &SqlitePool) -> Result<String, DbError> {
    Ok(
        sqlx::query_scalar("SELECT COALESCE(strftime('%Y-%m', 'now'), '')")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn usage_state(
    pool: &SqlitePool,
    site_id: SiteId,
) -> Result<Option<TrafficUsageState>, DbError> {
    let id = site_id.get();
    let row = sqlx::query!(
        "SELECT month, bytes_used, log_offset, log_identity
         FROM site_traffic_usage WHERE site_id = ?",
        id
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| TrafficUsageState {
        month: row.month,
        bytes_used: row.bytes_used,
        log_offset: row.log_offset,
        log_identity: row.log_identity,
    }))
}

pub async fn set_usage_state(
    pool: &SqlitePool,
    site_id: SiteId,
    state: &TrafficUsageState,
) -> Result<(), DbError> {
    let id = site_id.get();
    sqlx::query!(
        "INSERT INTO site_traffic_usage (site_id, month, bytes_used, log_offset, log_identity)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(site_id) DO UPDATE SET
             month = excluded.month,
             bytes_used = excluded.bytes_used,
             log_offset = excluded.log_offset,
             log_identity = excluded.log_identity",
        id,
        state.month,
        state.bytes_used,
        state.log_offset,
        state.log_identity,
    )
    .execute(pool)
    .await?;
    Ok(())
}
