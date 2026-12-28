//! Writes an event down and tells the channels that are set up.

use std::path::PathBuf;

use acpalius_core::admin::{Channel, EmailAddress, NotifyTarget};
use acpalius_core::db::events::{self, Severity};
use acpalius_core::db::{self, accounts, config};
use acpalius_core::validation::SiteId;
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

    /// Whether `stamp` is news under `key`, and remembers it, so that a warning
    /// is not repeated every round. An empty stamp says it is over.
    pub async fn once(&self, key: &str, stamp: &str) -> bool {
        let before = config::setting(&self.pool, key).await.ok().flatten();
        if before.unwrap_or_default() == stamp {
            return false;
        }
        match config::set_setting(&self.pool, key, stamp).await {
            Ok(()) => !stamp.is_empty(),
            Err(error) => {
                tracing::warn!(%error, "cannot remember what was told");
                false
            }
        }
    }

    /// The e-mail channel once for each owner of the site, when both exist.
    async fn owner_targets(&self, site: SiteId) -> Vec<NotifyTarget> {
        let Some(channel) = self.target(Channel::Email).await else {
            return Vec::new();
        };
        let owners = accounts::site_owner_emails(&self.pool, site)
            .await
            .unwrap_or_default();
        owners
            .iter()
            .filter_map(|owner| EmailAddress::parse(owner).ok())
            .filter_map(|owner| {
                let mut target = channel.clone();
                let NotifyTarget::Email { to, .. } = &mut target else {
                    return None;
                };
                *to = owner;
                Some(target)
            })
            .collect()
    }

    /// News about one site goes to its owners by e-mail, in Turkish and
    /// English. The administrator's channels get it only when no owner could
    /// be written to. `english` is also the line on the Events page.
    pub async fn deliver_to_site(
        &self,
        site: SiteId,
        severity: Severity,
        english: &str,
        turkish: &str,
    ) {
        let name = db::get_site(&self.pool, site)
            .await
            .map_or_else(|_| format!("site {site}"), |found| found.domain.to_string());
        let message = format!("{name}: {english}");
        tracing::warn!(source = name, message, "watchdog");
        if let Err(error) = events::record(&self.pool, severity, &name, &message, true).await {
            tracing::error!(%error, "cannot note the event");
        }
        let mut notice = Notice {
            severity,
            title: format!("ACpalius: {name}"),
            text: format!("{name}: {turkish}\n\n{message}"),
        };
        let mut told = false;
        for target in self.owner_targets(site).await {
            match outbound::notify(&target, &notice).await {
                Ok(()) => told = true,
                Err(error) => tracing::warn!(%error, "the site's owner was not written to"),
            }
        }
        if !told {
            notice.text = message;
            self.broadcast(&notice).await;
        }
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
        self.broadcast(&notice).await;
    }

    async fn broadcast(&self, notice: &Notice) {
        // All at once, so one slow service does not hold up the others.
        let [a, b, c, d, e] = Channel::ALL;
        tokio::join!(
            self.send(a, notice),
            self.send(b, notice),
            self.send(c, notice),
            self.send(d, notice),
            self.send(e, notice),
        );
    }
}
