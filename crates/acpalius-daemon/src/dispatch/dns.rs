//! DNS records through the Cloudflare account of the person asking. Their own
//! token is the only key: a domain that is not in their account has no zone
//! for them, whoever they are, and a record is only touched when it lies in
//! the site's own domain.

use acpalius_core::db::{self, DbError, cloudflare};
use acpalius_core::dns::{CfId, DnsProblem, DnsRecordInput, Zone, within};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;

use super::Dispatcher;
use crate::dns::Api;
use crate::secrets;
use crate::system::CommandRunner;

type Outcome = Result<DaemonResponse, (ErrorCode, String)>;

pub(super) fn problem(problem: DnsProblem) -> (ErrorCode, String) {
    tracing::warn!(%problem, "DNS request refused");
    (ErrorCode::Rejected, problem.code().to_owned())
}

pub(super) fn internal(error: &dyn std::fmt::Display) -> (ErrorCode, String) {
    tracing::error!(%error, "DNS request failed");
    (ErrorCode::Internal, "internal daemon error".into())
}

impl<R: CommandRunner> Dispatcher<R> {
    /// The site and the token of the person asking, opened.
    pub(super) async fn dns_access(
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

    pub(super) async fn dns_list(&self, user_id: i64, site_id: SiteId) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        let view = api.records(&zone, &site.domain).await.map_err(problem)?;
        Ok(DaemonResponse::Dns { view })
    }

    /// A record of the site, as the zone has it now.
    async fn own_record(
        api: &Api<'_>,
        zone: &Zone,
        site: &Site,
        id: &CfId,
    ) -> Result<acpalius_core::dns::DnsRecord, (ErrorCode, String)> {
        let record = api.record(zone, id).await.map_err(problem)?;
        if within(&record.name, &site.domain) {
            Ok(record)
        } else {
            Err(problem(DnsProblem::Foreign))
        }
    }

    pub(super) async fn dns_save(
        &self,
        user_id: i64,
        site_id: SiteId,
        record_id: Option<CfId>,
        record: DnsRecordInput,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        record.check(&site.domain).map_err(problem)?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        match record_id {
            Some(id) => {
                Self::own_record(&api, &zone, &site, &id).await?;
                api.replace(&zone, &id, &record).await.map_err(problem)?;
            }
            None => api.create(&zone, &record).await.map_err(problem)?,
        }
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn dns_delete(&self, user_id: i64, site_id: SiteId, id: CfId) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        Self::own_record(&api, &zone, &site, &id).await?;
        api.delete(&zone, &id).await.map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn dns_proxy(
        &self,
        user_id: i64,
        site_id: SiteId,
        id: CfId,
        proxied: bool,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = api.find_zone(&site.domain).await.map_err(problem)?;
        let current = Self::own_record(&api, &zone, &site, &id).await?;
        let can_proxy = acpalius_core::dns::DnsType::parse(&current.kind)
            .is_some_and(acpalius_core::dns::DnsType::can_proxy);
        if !can_proxy {
            return Err(problem(DnsProblem::Invalid));
        }
        api.proxy(&zone, &id, proxied).await.map_err(problem)?;
        Ok(DaemonResponse::Done)
    }
}
