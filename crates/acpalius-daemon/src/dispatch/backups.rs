//! Backup settings from the panel, and the worker that does the backups.

use acpalius_core::backup::{BackupSecrets, BackupSettings, BackupTarget};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};

use super::Dispatcher;
use super::admin::Outcome;
use crate::backup::BackupError;
use crate::system::CommandRunner;

/// What the person is told: a failure of the tools as it is, anything else only
/// that it failed, with the cause in the log.
fn told(what: &str, error: BackupError) -> (ErrorCode, String) {
    match error {
        BackupError::Failed(message) => {
            tracing::warn!(reason = %message, "{what}");
            (ErrorCode::Rejected, message)
        }
        other => {
            tracing::error!(error = %other, "{what}");
            (
                ErrorCode::Internal,
                format!("{what} failed, see the daemon's log"),
            )
        }
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn set_backup_settings(
        &self,
        settings: &BackupSettings,
        keys: &BackupSecrets,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        self.backups
            .save_settings(settings, keys)
            .await
            .map_err(|error| told("saving the backup settings", error))?;
        tracing::info!("backup settings changed");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn test_backup_target(&self, target: BackupTarget) -> Outcome {
        self.backups
            .probe(target)
            .await
            .map_err(|error| told("trying the backup place", error))?;
        Ok(DaemonResponse::Done)
    }

    /// Does the queued backups, restores and downloads, and starts the
    /// scheduled ones, until `shutdown` resolves.
    pub async fn work_backups(&self, shutdown: impl Future<Output = ()>) {
        self.backups.work(shutdown).await;
    }

    /// Does the malware scans that were asked for, and the nightly one.
    pub async fn work_malware(&self, shutdown: impl Future<Output = ()>) {
        self.malware.work(shutdown).await;
    }

    /// Installs and removes the PHP branches that were asked for.
    pub async fn work_php_versions(&self, shutdown: impl Future<Output = ()>) {
        self.php_versions.work(shutdown).await;
    }

    /// Writes the PHP branches found on the server, for the panel.
    pub async fn publish_php_versions(&self) {
        if let Err(error) = self.php_versions.publish().await {
            tracing::error!(%error, "the installed PHP branches were not recorded");
        }
    }
}
