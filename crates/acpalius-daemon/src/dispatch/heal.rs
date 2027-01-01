//! At the start: what `state.db` says an active site has is compared with what
//! is on disk, and rebuilt where it is missing or different. Healthy sites are
//! not touched, so starting the daemon restarts nothing.

use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, config, panel, services};
use acpalius_core::models::SiteStatus;
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure};
use crate::system::CommandRunner;
use crate::watchdog::notify::Alert;

/// The setting that keeps the version that ran last.
const VERSION_SEEN: &str = "daemon_version";

impl<R: CommandRunner> Dispatcher<R> {
    /// The vhost, pool and units as they should be, and whether they are.
    async fn is_current(&self, id: SiteId) -> Result<bool, Failure> {
        let site = db::get_site(&self.pool, id).await?;
        let config = config::site_config(&self.pool, id).await?;
        let redis = match site.redis_enabled {
            true => {
                let memory = services::redis_memory_mb(&self.pool, id).await?;
                self.redis.is_current(&site, memory)?
            }
            false => true,
        };
        let memcached = match services::memcached_mb(&self.pool, id).await? {
            0 => true,
            _ if !self.redis.memcached_installed() => true,
            memory => self.redis.memcached_is_current(&site, memory)?,
        };
        Ok(redis
            && memcached
            && self.certificate_is_current(id).await?
            && self.cron_is_current(id).await?
            // A static site and a proxy have no pool to compare.
            && (!site.kind.runs_php() || self.cages.is_current(&site, &config.php).await?)
            && self.vhosts.is_current(&site, &config)?)
    }

    async fn heal_site(&self, id: SiteId) -> Result<bool, Failure> {
        let _gate = self.gate.lock().await;
        // A vhost that cannot be rendered counts as broken; applying says why.
        if self.is_current(id).await.unwrap_or(false) {
            return Ok(false);
        }
        self.apply_site(id).await?;
        self.sync_redis(id).await?;
        Ok(true)
    }

    /// The panel said it would tell when its update is done: a start with
    /// another version than the last one is that moment.
    pub async fn announce_version(&self, version: &str) {
        let before = config::setting(&self.pool, VERSION_SEEN)
            .await
            .ok()
            .flatten();
        if before.as_deref() == Some(version) {
            return;
        }
        if let Err(error) = config::set_setting(&self.pool, VERSION_SEEN, version).await {
            tracing::warn!(%error, "cannot remember the version");
            return;
        }
        // A first start is an installation, not an update.
        if before.is_some() {
            let alert = Alert {
                severity: Severity::Info,
                source: "updates".into(),
                message: format!("the panel was updated to {version}"),
                announce: true,
            };
            self.notifier().deliver(&alert).await;
        }
    }

    /// Returns how many sites were rebuilt.
    pub async fn heal(&self) -> usize {
        let sites = match panel::list_sites(&self.pool).await {
            Ok(sites) => sites,
            Err(error) => {
                tracing::error!(%error, "cannot check the sites");
                return 0;
            }
        };
        // A new version writes files differently: rebuilding them is expected.
        let updated = matches!(
            config::setting(&self.pool, VERSION_SEEN).await,
            Ok(Some(seen)) if seen != env!("CARGO_PKG_VERSION")
        );
        let mut healed = 0;
        for site in sites
            .iter()
            .filter(|site| matches!(site.status, SiteStatus::Active | SiteStatus::Suspended))
        {
            let (severity, message) = match self.heal_site(site.id).await {
                Ok(false) => continue,
                Ok(true) => {
                    healed += 1;
                    if updated {
                        (
                            Severity::Info,
                            "configuration rebuilt for the new version".to_owned(),
                        )
                    } else {
                        (
                            Severity::Warning,
                            "configuration was missing or changed; rebuilt from state.db"
                                .to_owned(),
                        )
                    }
                }
                Err(error) => {
                    tracing::error!(site_id = %site.id, %error, "cannot rebuild the site");
                    (
                        Severity::Critical,
                        format!("configuration could not be rebuilt: {}", error.public().1),
                    )
                }
            };
            let alert = Alert {
                severity,
                source: site.site_user.as_str().to_owned(),
                message,
                announce: severity != Severity::Info,
            };
            self.notifier().deliver(&alert).await;
        }
        healed
    }
}
