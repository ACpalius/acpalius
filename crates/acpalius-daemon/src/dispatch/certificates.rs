//! The certificate of a site: what a person brings, checked, sealed in
//! `state.db`, written as root-only files and put into the vhost. Each change
//! is undone when OpenResty refuses it.

use acpalius_core::certificate::{ChainPem, PrivateKeyPem};
use acpalius_core::db::certificates::{self as store, NewCertificate};
use acpalius_core::db::{self, DbError, config};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::SiteStatus;
use acpalius_core::validation::SiteId;

use super::{Dispatcher, Failure, unix_now};
use crate::certificates::{self, CertError};
use crate::secrets;
use crate::system::CommandRunner;

type Outcome = Result<DaemonResponse, (ErrorCode, String)>;

pub(super) const SOURCE_MANUAL: &str = "manual";
pub(super) const SOURCE_ORIGIN: &str = "cloudflare_origin";
pub(super) const SOURCE_LETSENCRYPT: &str = "letsencrypt";

fn fail(error: impl Into<Failure>) -> (ErrorCode, String) {
    let error = error.into();
    tracing::error!(%error, "certificate change failed");
    error.public()
}

fn sealing(error: &dyn std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "certificate key could not be sealed or opened");
    (ErrorCode::Internal, "internal daemon error".into())
}

/// What a site had before a change, to put back when the change fails.
struct Before {
    files: certificates::Snapshot,
    row: Option<(store::Installed, store::Material)>,
    original: bool,
}

impl<R: CommandRunner> Dispatcher<R> {
    async fn before(&self, id: SiteId) -> Result<Before, Failure> {
        let row = match (
            store::installed(&self.pool, id).await?,
            store::material(&self.pool, id).await?,
        ) {
            (Some(info), Some(material)) => Some((info, material)),
            _ => None,
        };
        Ok(Before {
            files: certificates::snapshot(&self.layout, id),
            original: row.is_some(),
            row,
        })
    }

    async fn undo(&self, id: SiteId, before: &Before) {
        let result = async {
            match &before.row {
                Some((info, material)) => {
                    store::save(
                        &self.pool,
                        id,
                        &NewCertificate {
                            source: &info.source,
                            chain_pem: &material.chain_pem,
                            sealed_key: &material.sealed_key,
                            issuer: &info.issuer,
                            fingerprint: &info.fingerprint,
                            not_before: info.not_before,
                            not_after: info.not_after,
                        },
                    )
                    .await?;
                    store::set_force_https(&self.pool, id, info.force_https).await?;
                }
                None => store::remove(&self.pool, id).await?,
            }
            certificates::restore(&self.layout, id, &before.files)?;
            Ok::<(), Failure>(())
        }
        .await;
        if let Err(error) = result {
            tracing::error!(%error, %id, "the previous certificate could not be put back");
        }
    }

    /// Writes the files of the stored certificate when they are missing or
    /// different, so a rebuilt server serves what `state.db` says.
    pub(super) async fn ensure_certificate_files(&self, id: SiteId) -> Result<(), Failure> {
        let Some(material) = store::material(&self.pool, id).await? else {
            return Ok(());
        };
        let key = secrets::open(&self.layout.secret_key, &material.sealed_key)
            .map_err(|error| Failure::Io(std::io::Error::other(error.to_string())))?;
        if !certificates::is_current(&self.layout, id, &material.chain_pem, &key) {
            certificates::write(&self.layout, id, &material.chain_pem, &key)?;
        }
        Ok(())
    }

    /// Whether the files on disk are the stored certificate (none, if none).
    pub(super) async fn certificate_is_current(&self, id: SiteId) -> Result<bool, Failure> {
        let Some(material) = store::material(&self.pool, id).await? else {
            return Ok(!self.layout.site_cert_files(id).0.exists());
        };
        Ok(secrets::open(&self.layout.secret_key, &material.sealed_key)
            .is_ok_and(|key| certificates::is_current(&self.layout, id, &material.chain_pem, &key)))
    }

    pub(super) async fn serving(
        &self,
        id: SiteId,
    ) -> Result<acpalius_core::models::Site, (ErrorCode, String)> {
        let site = db::get_site(&self.pool, id)
            .await
            .map_err(|error| match error {
                DbError::NotFound => (ErrorCode::NotFound, "site not found".to_owned()),
                other => fail(other),
            })?;
        if matches!(site.status, SiteStatus::Active | SiteStatus::Suspended) {
            Ok(site)
        } else {
            Err((ErrorCode::Refused, "the site is not set up".into()))
        }
    }

    pub(super) async fn reapply(&self, site: &acpalius_core::models::Site) -> Result<(), Failure> {
        let config = config::site_config(&self.pool, site.id).await?;
        self.vhosts.apply(site, &config).await?;
        Ok(())
    }

    pub(super) async fn install_certificate(
        &self,
        id: SiteId,
        chain: ChainPem,
        key: PrivateKeyPem,
    ) -> Outcome {
        self.install_with(id, chain, key, SOURCE_MANUAL).await
    }

    /// Checks, stores and serves a certificate, whoever it came from.
    pub(super) async fn install_with(
        &self,
        id: SiteId,
        chain: ChainPem,
        key: PrivateKeyPem,
        source: &str,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        let site = self.serving(id).await?;
        let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
        let leaf = certificates::check(
            self.runner.as_ref(),
            &self.layout,
            id,
            &site.domain,
            &chain,
            &key,
            now,
        )
        .await
        .map_err(|error| match error {
            CertError::Problem(problem) => {
                tracing::warn!(%id, %problem, "certificate refused");
                (ErrorCode::Rejected, problem.code().to_owned())
            }
            CertError::Io(error) => fail(error),
        })?;

        let sealed =
            secrets::seal(&self.layout.secret_key, key.expose()).map_err(|e| sealing(&e))?;
        let before = self.before(id).await.map_err(fail)?;
        let applied = async {
            certificates::write(&self.layout, id, chain.as_str(), key.expose())?;
            store::save(
                &self.pool,
                id,
                &NewCertificate {
                    source,
                    chain_pem: chain.as_str(),
                    sealed_key: &sealed,
                    issuer: &leaf.issuer,
                    fingerprint: &leaf.fingerprint,
                    not_before: leaf.not_before,
                    not_after: leaf.not_after,
                },
            )
            .await?;
            self.reapply(&site).await
        }
        .await;
        if let Err(error) = applied {
            self.undo(id, &before).await;
            return Err(fail(error));
        }
        tracing::info!(%id, fingerprint = %leaf.fingerprint, "certificate installed");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn remove_certificate(&self, id: SiteId) -> Outcome {
        let _gate = self.gate.lock().await;
        let site = self.serving(id).await?;
        let before = self.before(id).await.map_err(fail)?;
        if !before.original {
            return Ok(DaemonResponse::Done);
        }
        let applied = async {
            store::remove(&self.pool, id).await?;
            self.reapply(&site).await
        }
        .await;
        if let Err(error) = applied {
            self.undo(id, &before).await;
            return Err(fail(error));
        }
        // A certificate that is gone is not renewed.
        if let Err(error) = acpalius_core::db::acme::clear_renewal(&self.pool, id).await {
            tracing::error!(%error, %id, "renewal setting could not be removed");
        }
        // Only now does no vhost name the files any more.
        certificates::remove_files(&self.layout, id).map_err(fail)?;
        tracing::info!(%id, "certificate removed");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn set_force_https(&self, id: SiteId, enabled: bool) -> Outcome {
        let _gate = self.gate.lock().await;
        let site = self.serving(id).await?;
        let before = self.before(id).await.map_err(fail)?;
        if !before.original {
            return Err((ErrorCode::NotFound, "the site has no certificate".into()));
        }
        let applied = async {
            store::set_force_https(&self.pool, id, enabled).await?;
            self.reapply(&site).await
        }
        .await;
        if let Err(error) = applied {
            self.undo(id, &before).await;
            return Err(fail(error));
        }
        Ok(DaemonResponse::Done)
    }
}
