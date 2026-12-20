//! Writes an event down and tells the channels that are set up.

use std::path::PathBuf;

use acpalius_core::admin::{Channel, NotifyTarget};
use acpalius_core::db::config;
use acpalius_core::db::events::{self, Severity};
use sqlx::sqlite::SqlitePool;

use crate::outbound::{self, Notice};
use crate::secrets;

/// Something that happened to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub severity: Severity,
    /// The unit, or what else it is about.
    pub source: String,
    pub message: String,
    /// Whether it rings the bell and goes to the channels.
    pub announce: bool,
}

#[derive(Debug, Clone)]
pub struct Notifier {
    pool: SqlitePool,
    secret_key: PathBuf,
}

impl Notifier {
    pub fn new(pool: SqlitePool, secret_key: PathBuf) -> Self {
        Self { pool, secret_key }
    }

    pub async fn target(&self, channel: Channel) -> Option<NotifyTarget> {
        let stored = config::setting(&self.pool, channel.setting())
            .await
            .ok()??;
        let text = secrets::open(&self.secret_key, &stored).ok()?;
        serde_json::from_str(&text).ok()
    }

    async fn send(&self, channel: Channel, notice: &Notice) {
        if let Some(target) = self.target(channel).await
            && let Err(error) = outbound::notify(&target, notice).await
        {
            tracing::warn!(channel = channel.as_str(), %error, "notification not sent");
        }
    }

    /// A failure is only logged: watching goes on without the messenger.
    pub async fn deliver(&self, alert: &Alert) {
        let Alert {
            severity,
            source,
            message,
            announce,
        } = alert;
        match severity {
            Severity::Critical => tracing::error!(source, message, "watchdog"),
            Severity::Warning => tracing::warn!(source, message, "watchdog"),
            Severity::Info => tracing::info!(source, message, "watchdog"),
        }
        if let Err(error) = events::record(&self.pool, *severity, source, message, *announce).await
        {
            tracing::error!(%error, "cannot note the event");
        }
        if !announce {
            return;
        }
        let notice = Notice {
            severity: *severity,
            title: format!("ACpalius: {source}"),
            // The first line: what follows is for the Events page.
            text: message.lines().next().unwrap_or_default().to_owned(),
        };
        // All at once, so one slow service does not hold up the others.
        let [a, b, c, d, e] = Channel::ALL;
        tokio::join!(
            self.send(a, &notice),
            self.send(b, &notice),
            self.send(c, &notice),
            self.send(d, &notice),
            self.send(e, &notice),
        );
    }
}
