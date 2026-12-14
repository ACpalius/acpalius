//! The ports the administrator opened.

use sqlx::sqlite::SqlitePool;

use super::DbError;
use crate::admin::{PortRule, Protocol};

pub async fn rules(pool: &SqlitePool) -> Result<Vec<PortRule>, DbError> {
    let rows = sqlx::query!("SELECT port, protocol FROM firewall_rules ORDER BY port, protocol")
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|row| {
            // The web process can write this file, so it is checked again.
            let port = u16::try_from(row.port).unwrap_or(0).to_string();
            Ok(PortRule::parse(&port, &row.protocol)?)
        })
        .collect()
}

pub async fn open(pool: &SqlitePool, rule: PortRule) -> Result<(), DbError> {
    let (port, protocol) = (i64::from(rule.port), rule.protocol.as_str());
    sqlx::query!(
        "INSERT OR IGNORE INTO firewall_rules (port, protocol) VALUES (?, ?)",
        port,
        protocol
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn close(pool: &SqlitePool, rule: PortRule) -> Result<(), DbError> {
    let (port, protocol) = (i64::from(rule.port), Protocol::as_str(rule.protocol));
    sqlx::query!(
        "DELETE FROM firewall_rules WHERE port = ? AND protocol = ?",
        port,
        protocol
    )
    .execute(pool)
    .await?;
    Ok(())
}
