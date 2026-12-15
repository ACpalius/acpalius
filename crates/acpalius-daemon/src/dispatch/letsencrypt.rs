//! Certificates from Let's Encrypt for a site: ordering, proving the domain
//! (a file on port 80, or a TXT record in the asker's own Cloudflare account),
//! installing the result, and renewing it before it runs out.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use acpalius_core::acme::{ACME_STAGING_SETTING, AcmeMethod, AcmePlan, AcmeProblem};
use acpalius_core::certificate::ChainPem;
use acpalius_core::db::acme as store;
use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, accounts, audit, cloudflare, config};
use acpalius_core::dns::{DnsProblem, DnsRecordInput, DnsType, Zone};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;
use data_encoding::BASE64;

use super::certificates::SOURCE_LETSENCRYPT;
use super::{Dispatcher, unix_now};
use crate::acme::{self, Client, Order};
use crate::dns::Api;
use crate::secrets;
use crate::system::CommandRunner;

type Outcome = Result<DaemonResponse, (ErrorCode, String)>;
type Refusal = (ErrorCode, String);

/// How often an order is looked at while Let's Encrypt works on it.
const POLL: Duration = Duration::from_secs(3);
/// A certificate is renewed when it ends within this many days.
const RENEW_DAYS: i64 = 30;
/// A failed renewal is tried again after this many hours.
const RETRY_HOURS: i64 = 12;
const CHECK_EVERY: Duration = Duration::from_secs(3600);

fn refused(problem: AcmeProblem) -> Refusal {
    tracing::warn!(%problem, "Let's Encrypt request refused");
    (ErrorCode::Rejected, problem.code().to_owned())
}

fn dns_refused(problem: DnsProblem) -> Refusal {
    tracing::warn!(%problem, "DNS challenge refused");
    (ErrorCode::Rejected, problem.code().to_owned())
}

fn internal(error: &dyn std::fmt::Display) -> Refusal {
    tracing::error!(%error, "Let's Encrypt request failed");
    (ErrorCode::Internal, "internal daemon error".into())
}

/// What has to be taken away again once the domain is proven or not.
#[derive(Default)]
struct Cleanup {
    files: Vec<PathBuf>,
    /// Values of the TXT records made under `_acme-challenge`.
    txt: Vec<String>,
}

/// Tokens are base64url: nothing else may become a file name.
fn token_ok(token: &str) -> bool {
    (1..=128).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

struct Dns<'a> {
    api: Api<'a>,
    zone: Zone,
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn set_acme_staging(&self, enabled: bool) -> Outcome {
        config::set_setting(
            &self.pool,
            ACME_STAGING_SETTING,
            if enabled { "1" } else { "0" },
        )
        .await
        .map_err(|e| internal(&e))?;
        Ok(DaemonResponse::Done)
    }

    async fn write_token(&self, token: &str, text: &str) -> Result<PathBuf, Refusal> {
        if !token_ok(token) {
            return Err(refused(AcmeProblem::Server));
        }
        let dir = &self.layout.acme_dir;
        fs::create_dir_all(dir).map_err(|e| internal(&e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755))
                .map_err(|e| internal(&e))?;
        }
        let path = dir.join(token);
        fs::write(&path, text).map_err(|e| internal(&e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
                .map_err(|e| internal(&e))?;
        }
        Ok(path)
    }

    /// Proves every name of the order, one authorization at a time.
    async fn prove(
        &self,
        client: &mut Client<'_>,
        order: &Order,
        method: AcmeMethod,
        dns: Option<&Dns<'_>>,
        cleanup: &mut Cleanup,
    ) -> Result<(), Refusal> {
        for url in &order.authorizations {
            let authorization = client.authorization(url).await.map_err(refused)?;
            if authorization.status == "valid" {
                continue;
            }
            let kind = match method {
                AcmeMethod::Http => "http-01",
                AcmeMethod::Dns => "dns-01",
            };
            let challenge = authorization
                .challenge(kind)
                .ok_or_else(|| refused(AcmeProblem::Method))?
                .clone();
            match (method, dns) {
                (AcmeMethod::Http, _) => {
                    let text = client.key_authorization(&challenge.token);
                    let path = self.write_token(&challenge.token, &text).await?;
                    cleanup.files.push(path);
                }
                (AcmeMethod::Dns, Some(dns)) => {
                    let value = client.dns_value(&challenge.token);
                    let input = DnsRecordInput {
                        kind: DnsType::Txt,
                        name: format!("_acme-challenge.{}", authorization.name),
                        content: value.clone(),
                        ttl: 60,
                        proxied: false,
                        priority: None,
                    };
                    dns.api
                        .create(&dns.zone, &input)
                        .await
                        .map_err(dns_refused)?;
                    cleanup.txt.push(value);
                }
                (AcmeMethod::Dns, None) => return Err(refused(AcmeProblem::Method)),
            }
            client.respond(&challenge).await.map_err(refused)?;
            client.wait_valid(url).await.map_err(refused)?;
        }
        Ok(())
    }

    /// Takes the challenge files and records away; failures are only logged.
    async fn clean(&self, cleanup: &Cleanup, dns: Option<&Dns<'_>>, site: &Site) {
        for path in &cleanup.files {
            if let Err(error) = fs::remove_file(path) {
                tracing::warn!(%error, "challenge file could not be removed");
            }
        }
        let Some(dns) = dns.filter(|_| !cleanup.txt.is_empty()) else {
            return;
        };
        let name = format!("_acme-challenge.{}", site.domain);
        match dns.api.records(&dns.zone, &site.domain).await {
            Ok(view) => {
                for record in view.records.iter().filter(|record| {
                    record.kind == "TXT"
                        && record.name == name
                        && cleanup
                            .txt
                            .iter()
                            .any(|v| v == record.content.trim_matches('"'))
                }) {
                    if let Err(error) = dns.api.delete(&dns.zone, &record.id).await {
                        tracing::warn!(%error, "challenge record could not be removed");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "challenge records could not be listed"),
        }
    }

    pub(super) async fn issue_letsencrypt(
        &self,
        user_id: i64,
        site_id: SiteId,
        plan: AcmePlan,
    ) -> Outcome {
        let site = self.serving(site_id).await?;
        let plan = AcmePlan::new(plan.method, plan.include_www, plan.wildcard)
            .ok_or_else(|| refused(AcmeProblem::Method))?;
        let email = accounts::email(&self.pool, user_id)
            .await
            .map_err(|e| internal(&e))?
            .ok_or_else(|| refused(AcmeProblem::NoEmail))?;
        let staging = config::setting(&self.pool, ACME_STAGING_SETTING)
            .await
            .map_err(|e| internal(&e))?
            .is_some_and(|value| value == "1");
        let (directory, server) = if staging {
            (acme::STAGING, "staging")
        } else {
            (acme::PRODUCTION, "production")
        };

        // A TXT record is made in the asker's own account, or not at all.
        let token = if plan.method == AcmeMethod::Dns {
            let sealed = cloudflare::sealed_token(&self.pool, user_id)
                .await
                .map_err(|e| internal(&e))?
                .ok_or_else(|| dns_refused(DnsProblem::NotConnected))?;
            Some(secrets::open(&self.layout.secret_key, &sealed).map_err(|e| internal(&e))?)
        } else {
            None
        };
        let api = token.as_deref().map(|token| Api {
            transport: self.cloudflare.as_ref(),
            token,
        });
        let dns = match api {
            Some(api) => {
                let zone = api.find_zone(&site.domain).await.map_err(dns_refused)?;
                Some(Dns { api, zone })
            }
            None => None,
        };

        if plan.method == AcmeMethod::Http {
            // The vhost must have the challenge location before Let's Encrypt asks.
            let _gate = self.gate.lock().await;
            self.reapply(&site).await.map_err(|e| internal(&e))?;
        }

        let stored = store::account(&self.pool, user_id, server)
            .await
            .map_err(|e| internal(&e))?;
        let (key, kid) = match &stored {
            Some(account) => {
                let text = secrets::open(&self.layout.secret_key, &account.key_enc)
                    .map_err(|e| internal(&e))?;
                let bytes = BASE64.decode(text.as_bytes()).map_err(|e| internal(&e))?;
                (
                    acme::key_from_bytes(&bytes).map_err(refused)?,
                    Some(account.kid.clone()),
                )
            }
            None => (acme::new_key().map_err(refused)?, None),
        };
        let key_text = BASE64.encode(&key.to_bytes());
        let mut client = Client::connect(self.acme.as_ref(), directory, key, kid, POLL)
            .await
            .map_err(refused)?;
        match &stored {
            Some(account) if account.email == email => {}
            Some(_) => client.update_contact(&email).await.map_err(refused)?,
            None => {
                client.register(&email).await.map_err(refused)?;
            }
        }
        if stored.as_ref().is_none_or(|account| account.email != email) {
            let kid = client.kid().ok_or_else(|| refused(AcmeProblem::Server))?;
            let sealed =
                secrets::seal(&self.layout.secret_key, &key_text).map_err(|e| internal(&e))?;
            store::save_account(
                &self.pool,
                user_id,
                server,
                &store::Account {
                    email: email.clone(),
                    key_enc: sealed,
                    kid,
                },
            )
            .await
            .map_err(|e| internal(&e))?;
        }

        let names = plan.names(site.domain.as_str());
        let order = client.order(&names).await.map_err(refused)?;
        let mut cleanup = Cleanup::default();
        let proven = self
            .prove(&mut client, &order, plan.method, dns.as_ref(), &mut cleanup)
            .await;
        self.clean(&cleanup, dns.as_ref(), &site).await;
        proven?;

        let (key, csr) = crate::certificates::new_request_for(
            self.runner.as_ref(),
            &self.layout,
            site_id,
            &site.domain,
            &names,
        )
        .await
        .map_err(|e| internal(&e))?;
        let der = acme::csr_der(&csr).ok_or_else(|| refused(AcmeProblem::Server))?;
        let url = client.finalize(&order, &der).await.map_err(refused)?;
        let pem = client.certificate(&url).await.map_err(refused)?;
        let chain = ChainPem::parse(&pem).map_err(|_| refused(AcmeProblem::Server))?;

        let installed = self
            .install_with(site_id, chain, key, SOURCE_LETSENCRYPT)
            .await?;
        store::set_renewal(&self.pool, site_id, user_id, plan)
            .await
            .map_err(|e| internal(&e))?;
        let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
        store::note_attempt(&self.pool, site_id, now, "")
            .await
            .map_err(|e| internal(&e))?;
        Ok(installed)
    }

    /// Renews what ends soon, for as long as `shutdown` has not resolved.
    pub async fn renew(&self, shutdown: impl std::future::Future<Output = ()>) {
        tokio::pin!(shutdown);
        loop {
            self.renew_due().await;
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                () = tokio::time::sleep(CHECK_EVERY) => {}
            }
        }
    }

    /// One pass over the certificates that are due.
    pub async fn renew_due(&self) -> usize {
        let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
        let due = store::due(
            &self.pool,
            now + RENEW_DAYS * 86_400,
            now - RETRY_HOURS * 3_600,
        )
        .await
        .unwrap_or_else(|error| {
            tracing::error!(%error, "renewals could not be listed");
            Vec::new()
        });
        for site_id in &due {
            self.renew_one(*site_id, now).await;
        }
        due.len()
    }

    async fn renew_one(&self, site_id: SiteId, now: i64) {
        let renewal = match store::renewal_of(&self.pool, site_id).await {
            Ok(Some(renewal)) => renewal,
            Ok(None) => return,
            Err(error) => {
                tracing::error!(%error, %site_id, "renewal could not be read");
                return;
            }
        };
        let reply = match self
            .issue_letsencrypt(renewal.user_id, site_id, renewal.plan)
            .await
        {
            Ok(_) => None,
            Err((_, code)) => Some(code),
        };
        let (domain, ok) = (
            db::get_site(&self.pool, site_id)
                .await
                .map_or_else(|_| site_id.to_string(), |site| site.domain.to_string()),
            reply.is_none(),
        );
        let detail = match &reply {
            None => format!("{domain}: renewed"),
            Some(code) => format!("{domain}: {code}"),
        };
        if let Err(error) = audit::record(&self.pool, "system", "ssl.renew", &detail, ok).await {
            tracing::error!(%error, "renewal could not be written to the audit log");
        }
        if let Some(code) = &reply {
            tracing::warn!(%site_id, code, "certificate renewal failed");
            if let Err(error) = store::note_attempt(&self.pool, site_id, now, code).await {
                tracing::error!(%error, "renewal result could not be saved");
            }
            if let Err(error) = db::events::record(
                &self.pool,
                Severity::Warning,
                "letsencrypt",
                &format!("The certificate of {domain} could not be renewed ({code})"),
                true,
            )
            .await
            {
                tracing::error!(%error, "renewal event could not be saved");
            }
        }
    }
}
