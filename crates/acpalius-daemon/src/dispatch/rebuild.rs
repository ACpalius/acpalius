//! `acpalius-cli rebuild-all`: everything `state.db` describes is written
//! again, whether the files on disk look right or not. `heal` leaves sound
//! sites alone; this does not, and it goes on past a site that fails.

use acpalius_core::db::panel;
use acpalius_core::ipc::{DaemonResponse, RebuildReport, SiteRebuild};
use acpalius_core::models::SiteStatus;

use super::{Dispatcher, Failure};
use crate::system::CommandRunner;

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn rebuild_all(&self) -> DaemonResponse {
        // Server settings first: sshd with the SSH keys of every site, the
        // panel's vhost and certificate, the firewall and the shared services.
        let server_error = match self.apply_server_config().await {
            DaemonResponse::Error { message, .. } => Some(message),
            _ => None,
        };
        let sites = match panel::list_sites(&self.pool).await {
            Ok(sites) => sites,
            Err(error) => {
                tracing::error!(%error, "cannot list the sites for the rebuild");
                let (_, message) = Failure::from(error).public();
                return DaemonResponse::Rebuilt {
                    report: RebuildReport {
                        server_error: server_error.or(Some(message)),
                        sites: Vec::new(),
                    },
                };
            }
        };

        let mut rebuilt = Vec::new();
        for site in sites
            .iter()
            .filter(|site| site.status == SiteStatus::Active)
        {
            let error = match self.rebuild_site(site.id).await {
                Ok(()) => None,
                Err(error) => {
                    tracing::error!(site_id = %site.id, %error, "cannot rebuild the site");
                    Some(error.public().1)
                }
            };
            rebuilt.push(SiteRebuild {
                site_user: site.site_user.as_str().to_owned(),
                domain: site.domain.to_string(),
                error,
            });
        }
        let report = RebuildReport {
            server_error,
            sites: rebuilt,
        };
        tracing::info!(
            sites = report.sites.len(),
            failures = report.failures(),
            "rebuilt everything from state.db"
        );
        DaemonResponse::Rebuilt { report }
    }

    /// Cage, cache, certificate files, vhost and cron timers, then the SFTP
    /// keys and Redis.
    async fn rebuild_site(&self, id: acpalius_core::validation::SiteId) -> Result<(), Failure> {
        let _gate = self.gate.lock().await;
        self.apply_site(id).await?;
        self.sync_ssh_keys(id).await?;
        self.sync_redis(id).await?;
        Ok(())
    }
}
