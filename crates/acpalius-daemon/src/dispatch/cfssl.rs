//! Cloudflare's encryption for a site: the zone's mode, and an Origin CA
//! certificate for the server behind it. Like DNS, it uses the token of the
//! person asking and nobody else's.

use acpalius_core::certificate::ChainPem;
use acpalius_core::cfssl::{CfSslState, ChosenMode, OriginValidity};
use acpalius_core::db::{self, DbError, cloudflare};
use acpalius_core::dns::{DnsProblem, DnsType};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;

use super::Dispatcher;
use super::certificates::SOURCE_ORIGIN;
use crate::dns::Api;
use crate::secrets;
use crate::system::CommandRunner;

type Outcome = Result<DaemonResponse, (ErrorCode, String)>;

fn problem(problem: DnsProblem) -> (ErrorCode, String) {
    tracing::warn!(%problem, "Cloudflare encryption request refused");
    (ErrorCode::Rejected, problem.code().to_owned())
}

fn internal(error: &dyn std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "Cloudflare encryption request failed");
    (ErrorCode::Internal, "internal daemon error".into())
}

impl<R: CommandRunner> Dispatcher<R> {
    async fn cf_access(
        &self,
        user_id: i64,
        site_id: SiteId,
    ) -> Result<(Site, String), (ErrorCode, String)> {
        let site = db::get_site(&self.pool, site_id)
            .await
            .map_err(|error| match error {
                DbError::NotFound => (ErrorCode::NotFound, "site not found".to_owned()),
                other => internal(&other),
            })?;
        let sealed = cloudflare::sealed_token(&self.pool, user_id)
            .await
            .map_err(|e| internal(&e))?
            .ok_or_else(|| problem(DnsProblem::NotConnected))?;
        let token = secrets::open(&self.layout.secret_key, &sealed).map_err(|e| internal(&e))?;
        Ok((site, token))
    }

    pub(super) async fn cf_ssl_get(&self, user_id: i64, site_id: SiteId) -> Outcome {
        let (site, token) = self.cf_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        let mode = api.ssl_mode(&zone).await.map_err(problem)?;
        let view = api.records(&zone, &site.domain).await.map_err(problem)?;
        let proxied = view.records.iter().any(|record| {
            record.name == site.domain.as_str()
                && record.proxied
                && DnsType::parse(&record.kind).is_some_and(DnsType::can_proxy)
        });
        Ok(DaemonResponse::CfSsl {
            state: CfSslState { mode, proxied },
        })
    }

    pub(super) async fn cf_ssl_set(
        &self,
        user_id: i64,
        site_id: SiteId,
        mode: ChosenMode,
    ) -> Outcome {
        let (site, token) = self.cf_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        api.set_ssl_mode(&zone, mode).await.map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn issue_origin_certificate(
        &self,
        user_id: i64,
        site_id: SiteId,
        validity: OriginValidity,
    ) -> Outcome {
        let (site, token) = self.cf_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        // The zone first: no key is made for a domain that is not theirs.
        api.find_zone(&site.domain).await.map_err(problem)?;
        let (key, csr) = crate::certificates::new_request(
            self.runner.as_ref(),
            &self.layout,
            site_id,
            &site.domain,
        )
        .await
        .map_err(|e| internal(&e))?;
        let hostnames = [site.domain.to_string(), format!("*.{}", site.domain)];
        let pem = api
            .origin_certificate(&csr, &hostnames, validity)
            .await
            .map_err(problem)?;
        let chain = ChainPem::parse(&pem).map_err(|_| problem(DnsProblem::Api))?;
        self.install_with(site_id, chain, key, SOURCE_ORIGIN).await
    }
}
