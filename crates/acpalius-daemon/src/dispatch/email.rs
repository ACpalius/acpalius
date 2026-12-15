//! Cloudflare Email Routing for a site, through the Cloudflare account of the
//! person asking. Their own token is the only key. Email Routing works on a
//! whole zone, so it is offered only for a domain that is a zone itself: a
//! catch-all or a switch there then concerns nothing but that domain. A rule is
//! changed only after the zone has shown it is about an address of the site.

use acpalius_core::admin::EmailAddress;
use acpalius_core::dns::{CfId, DnsProblem, Zone};
use acpalius_core::email::{Action, CatchAllInput, EmailRuleInput, EmailView};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;

use super::Dispatcher;
use super::dns::problem;
use crate::dns::Api;
use crate::system::CommandRunner;

type Outcome = Result<DaemonResponse, (ErrorCode, String)>;

/// The zone of the site, refused unless it is the site's domain itself.
async fn own_zone(api: &Api<'_>, site: &Site) -> Result<Zone, (ErrorCode, String)> {
    let zone = api.find_zone(&site.domain).await.map_err(problem)?;
    if zone.name == site.domain.as_str() {
        Ok(zone)
    } else {
        Err(problem(DnsProblem::NotApex))
    }
}

/// A destination must be one the account has verified.
async fn verified(api: &Api<'_>, zone: &Zone, action: &Action) -> Result<(), (ErrorCode, String)> {
    let Action::Forward(to) = action else {
        return Ok(());
    };
    let account = api.account_of(zone).await.map_err(problem)?;
    let known = api.destinations(&account).await.map_err(problem)?;
    match known
        .iter()
        .find(|destination| destination.email == to.as_str().to_ascii_lowercase())
    {
        Some(destination) if destination.verified => Ok(()),
        Some(_) => Err(problem(DnsProblem::Unverified)),
        None => Err(problem(DnsProblem::Invalid)),
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn email_list(&self, user_id: i64, site_id: SiteId) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        let (enabled, status) = api.email_status(&zone).await.map_err(problem)?;
        let rules = api
            .email_rules(&zone, &site.domain)
            .await
            .map_err(problem)?;
        let catch_all = api.catch_all(&zone).await.map_err(problem)?;
        let account = api.account_of(&zone).await.map_err(problem)?;
        let destinations = api.destinations(&account).await.map_err(problem)?;
        Ok(DaemonResponse::Email {
            view: EmailView {
                zone,
                status,
                enabled,
                rules,
                catch_all,
                destinations,
            },
        })
    }

    pub(super) async fn email_set_routing(
        &self,
        user_id: i64,
        site_id: SiteId,
        enabled: bool,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        api.set_email_routing(&zone, enabled)
            .await
            .map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn email_rule_save(
        &self,
        user_id: i64,
        site_id: SiteId,
        rule_id: Option<CfId>,
        rule: EmailRuleInput,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        rule.check().map_err(problem)?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        verified(&api, &zone, &rule.action).await?;
        match rule_id {
            Some(id) => {
                api.email_rule(&zone, &id, &site.domain)
                    .await
                    .map_err(problem)?;
                api.replace_email_rule(&zone, &id, &rule, &site.domain)
                    .await
                    .map_err(problem)?;
            }
            None => api
                .create_email_rule(&zone, &rule, &site.domain)
                .await
                .map_err(problem)?,
        }
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn email_rule_delete(
        &self,
        user_id: i64,
        site_id: SiteId,
        rule_id: CfId,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        api.email_rule(&zone, &rule_id, &site.domain)
            .await
            .map_err(problem)?;
        api.delete_email_rule(&zone, &rule_id)
            .await
            .map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn email_catch_all(
        &self,
        user_id: i64,
        site_id: SiteId,
        catch_all: CatchAllInput,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        verified(&api, &zone, &catch_all.action).await?;
        api.set_catch_all(&zone, &catch_all)
            .await
            .map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn email_destination_add(
        &self,
        user_id: i64,
        site_id: SiteId,
        address: EmailAddress,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        let account = api.account_of(&zone).await.map_err(problem)?;
        api.add_destination(&account, &address)
            .await
            .map_err(problem)?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn email_destination_delete(
        &self,
        user_id: i64,
        site_id: SiteId,
        destination_id: CfId,
    ) -> Outcome {
        let (site, token) = self.dns_access(user_id, site_id).await?;
        let api = Api {
            transport: self.cloudflare.as_ref(),
            token: &token,
        };
        let zone = own_zone(&api, &site).await?;
        let account = api.account_of(&zone).await.map_err(problem)?;
        // Only an address this account holds can be asked for.
        let held = api.destinations(&account).await.map_err(problem)?;
        if !held
            .iter()
            .any(|destination| destination.id == destination_id)
        {
            return Err(problem(DnsProblem::Foreign));
        }
        api.delete_destination(&account, &destination_id)
            .await
            .map_err(problem)?;
        Ok(DaemonResponse::Done)
    }
}
