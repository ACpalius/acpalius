//! Certificates from Let's Encrypt for a site: ordering, proving the domain
//! (a file on port 80, or a TXT record in the asker's own Cloudflare account),
//! installing the result, and renewing it before it runs out.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use acpalius_core::acme::{
    ACME_STAGING_SETTING, AcmeMethod, AcmePlan, AcmeProblem, AcmeProgress, AcmeStage,
};
use acpalius_core::admin::{Certificate, PanelAccess};
use acpalius_core::certificate::{ChainPem, PrivateKeyPem};
use acpalius_core::db::access::WwwRedirect;
use acpalius_core::db::acme as store;
use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, DbError, accounts, audit, cloudflare, config, roles};
use acpalius_core::dns::{DnsProblem, DnsRecordInput, DnsType, Zone};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{Role, Site};
use acpalius_core::validation::{DomainName, SiteId};
use data_encoding::BASE64;

use super::certificates::SOURCE_LETSENCRYPT;
use super::{Dispatcher, unix_now};
use crate::acme::{self, Client, Order};
use crate::dns::Api;
use crate::panel_access;
use crate::panel_access::CertBackup;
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
/// Least time between an order Let's Encrypt refused and the next for a site.
const COOLDOWN: Duration = Duration::from_secs(60);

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

/// What the certificate is for: a hosted site, or the panel's own name.
enum Target<'a> {
    Site(&'a Site),
    Panel,
}

struct Dns<'a> {
    api: Api<'a>,
    zone: Zone,
}

impl<R: CommandRunner> Dispatcher<R> {
    /// Records where the order of `id` stands; the panel draws it.
    fn note(&self, id: Option<SiteId>, stage: AcmeStage) {
        let Some(id) = id else { return };
        if let Ok(mut all) = self.acme_progress.lock() {
            all.insert(
                id,
                AcmeProgress {
                    running: stage != AcmeStage::Done,
                    stage,
                    error: String::new(),
                    detail: String::new(),
                },
            );
        }
    }

    fn note_failed(&self, id: SiteId, error: &str) {
        if let Ok(mut all) = self.acme_progress.lock() {
            let stage = all
                .get(&id)
                .map_or(AcmeStage::Preparing, |known| known.stage);
            let detail = all
                .get(&id)
                .map_or_else(String::new, |known| known.detail.clone());
            all.insert(
                id,
                AcmeProgress {
                    running: false,
                    stage,
                    error: error.to_owned(),
                    detail,
                },
            );
        }
    }

    fn note_detail(&self, id: Option<SiteId>, detail: String) {
        let Some(id) = id else { return };
        if let Ok(mut all) = self.acme_progress.lock()
            && let Some(progress) = all.get_mut(&id)
        {
            progress.detail = detail;
        }
    }

    pub(super) fn acme_progress_of(&self, id: SiteId) -> Option<AcmeProgress> {
        self.acme_progress.lock().ok()?.get(&id).cloned()
    }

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

    /// A site with no certificate yet borrows the panel's self-signed one for
    /// the proof. Without it only plain HTTP can be proven, so a failure here
    /// is logged, not fatal.
    async fn open_challenge_tls(&self, site: &Site, names: &[String]) {
        let (chain, _) = self.layout.site_cert_files(site.id);
        let cert = self.layout.panel_tls_dir.join("fullchain.pem");
        let key = self.layout.panel_tls_dir.join("privkey.pem");
        if chain.exists() || !cert.exists() || !key.exists() {
            return;
        }
        if let Err(error) = self
            .vhosts
            .open_challenge(site.id, names, &cert, &key)
            .await
        {
            tracing::warn!(%error, "HTTPS could not be opened for the proof");
        }
    }

    /// Proves every name of the order, one authorization at a time.
    async fn prove(
        &self,
        client: &mut Client<'_>,
        order: &Order,
        method: AcmeMethod,
        progress: Option<SiteId>,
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
            client.wait_valid(url).await.map_err(|(problem, detail)| {
                self.note_detail(progress, detail);
                refused(problem)
            })?;
        }
        Ok(())
    }

    /// Takes the challenge files and records away; failures are only logged.
    async fn clean(&self, cleanup: &Cleanup, dns: Option<&Dns<'_>>, domain: &DomainName) {
        for path in &cleanup.files {
            if let Err(error) = fs::remove_file(path) {
                tracing::warn!(%error, "challenge file could not be removed");
            }
        }
        let Some(dns) = dns.filter(|_| !cleanup.txt.is_empty()) else {
            return;
        };
        let name = format!("_acme-challenge.{domain}");
        match dns.api.records(&dns.zone, domain).await {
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

    /// Proves `domain` to Let's Encrypt and returns the certificate chain with
    /// the key made for it. Where the file for HTTP-01 is served from, and
    /// which zone a TXT record goes to, depend on `target`.
    async fn obtain(
        &self,
        user_id: i64,
        domain: &DomainName,
        stem: &str,
        plan: AcmePlan,
        target: Target<'_>,
    ) -> Result<(ChainPem, PrivateKeyPem), Refusal> {
        let progress = match &target {
            Target::Site(site) => Some(site.id),
            Target::Panel => None,
        };
        self.note(progress, AcmeStage::Preparing);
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
                let zone = api.find_zone(domain).await.map_err(dns_refused)?;
                Some(Dns { api, zone })
            }
            None => None,
        };

        if plan.method == AcmeMethod::Http {
            self.note(progress, AcmeStage::Vhost);
        }
        if plan.method == AcmeMethod::Http {
            // The vhost must have the challenge location before Let's Encrypt asks.
            let _gate = self.gate.lock().await;
            match target {
                // Read again under the gate: the site may have changed, or been
                // suspended, while this order waited for it.
                Target::Site(site) => {
                    let site = self.serving(site.id).await?;
                    self.reapply(&site).await.map_err(|e| internal(&e))?;
                }
                Target::Panel => self.restore_panel_vhost_checked().await?,
            }
        }

        self.note(progress, AcmeStage::Account);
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

        self.note(progress, AcmeStage::Order);
        let names = plan.names(domain.as_str());
        let order = client.order(&names).await.map_err(refused)?;
        self.note(progress, AcmeStage::Proving);
        if plan.method == AcmeMethod::Http
            && let Target::Site(site) = target
        {
            self.open_challenge_tls(site, &names).await;
        }
        let mut cleanup = Cleanup::default();
        let proven = self
            .prove(
                &mut client,
                &order,
                plan.method,
                progress,
                dns.as_ref(),
                &mut cleanup,
            )
            .await;
        if let Some(id) = progress
            && let Err(error) = self.vhosts.close_challenge(id).await
        {
            tracing::warn!(%error, "challenge server block could not be removed");
        }
        self.clean(&cleanup, dns.as_ref(), domain).await;
        proven?;

        self.note(progress, AcmeStage::Issuing);
        let (key, csr) = crate::certificates::new_request_staged(
            self.runner.as_ref(),
            &self.layout,
            stem,
            domain,
            &names,
        )
        .await
        .map_err(|e| internal(&e))?;
        let der = acme::csr_der(&csr).ok_or_else(|| refused(AcmeProblem::Server))?;
        let url = client.finalize(&order, &der).await.map_err(refused)?;
        let pem = client.certificate(&url).await.map_err(refused)?;
        let chain = ChainPem::parse(&pem).map_err(|_| refused(AcmeProblem::Server))?;
        Ok((chain, key))
    }

    pub(super) async fn issue_letsencrypt(
        &self,
        user_id: i64,
        site_id: SiteId,
        plan: AcmePlan,
    ) -> Outcome {
        if !self.claim_order(site_id) {
            return Err(refused(AcmeProblem::Busy));
        }
        let done = self.order_letsencrypt(user_id, site_id, plan).await;
        match &done {
            Ok(_) => self.note(Some(site_id), AcmeStage::Done),
            Err((_, message)) => {
                self.note_failed(site_id, message);
                // Only what cost an order at Let's Encrypt.
                if [AcmeProblem::Challenge, AcmeProblem::Server]
                    .iter()
                    .any(|problem| problem.code() == message)
                    && let Ok(mut failed) = self.acme_failed.lock()
                {
                    failed.insert(site_id, std::time::Instant::now());
                }
            }
        }
        done
    }

    /// Marks the order of `site_id` as running, unless one already is or the
    /// last one was refused a moment ago.
    fn claim_order(&self, site_id: SiteId) -> bool {
        let cooling = self.acme_failed.lock().is_ok_and(|failed| {
            failed
                .get(&site_id)
                .is_some_and(|at| at.elapsed() < COOLDOWN)
        });
        let Ok(mut all) = self.acme_progress.lock() else {
            return false;
        };
        if cooling || all.get(&site_id).is_some_and(|order| order.running) {
            return false;
        }
        all.insert(
            site_id,
            AcmeProgress {
                running: true,
                stage: AcmeStage::Preparing,
                error: String::new(),
                detail: String::new(),
            },
        );
        true
    }

    /// Whether `user_id` may still act on the site: a renewal runs under the
    /// account that ordered it, long after the order.
    async fn still_has_access(&self, user_id: i64, site_id: SiteId) -> Result<bool, DbError> {
        Ok(match accounts::role_of(&self.pool, user_id).await? {
            None => false,
            Some(Role::Admin) => true,
            Some(_) => {
                accounts::manages_site(&self.pool, user_id, site_id).await?
                    || roles::permissions_of(&self.pool, user_id)
                        .await?
                        .edits_sites()
            }
        })
    }

    async fn order_letsencrypt(&self, user_id: i64, site_id: SiteId, plan: AcmePlan) -> Outcome {
        let site = self.serving(site_id).await?;
        let plan = AcmePlan::new(plan.method, plan.include_www, plan.wildcard)
            .ok_or_else(|| refused(AcmeProblem::Method))?;
        // A name in the certificate must be one the site answers, or Let's
        // Encrypt gets a 404 for it.
        if plan.include_www && !site.domain.as_str().starts_with("www.") {
            let mut addresses = db::access::access(&self.pool, site_id)
                .await
                .map_err(|e| internal(&e))?
                .addresses;
            if addresses.www == WwwRedirect::Off {
                addresses.www = WwwRedirect::ToApex;
                db::access::set_addresses(&self.pool, site_id, &addresses)
                    .await
                    .map_err(|e| internal(&e))?;
            }
        }
        let (chain, key) = self
            .obtain(
                user_id,
                &site.domain,
                &site_id.file_stem(),
                plan,
                Target::Site(&site),
            )
            .await?;
        self.note(Some(site_id), AcmeStage::Installing);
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

    /// A certificate for the panel's own public name, from the account of the
    /// administrator `user_id`. Only that name is ever ordered: no `www`, no
    /// wildcard. The vhost keeps the old certificate when OpenResty refuses
    /// the new one.
    pub(super) async fn issue_panel_letsencrypt(
        &self,
        user_id: i64,
        method: AcmeMethod,
    ) -> Outcome {
        let role = accounts::role_of(&self.pool, user_id)
            .await
            .map_err(|e| internal(&e))?;
        if role != Some(Role::Admin) {
            return Err(refused(AcmeProblem::NotAdmin));
        }
        let domain = self
            .panel_domain()
            .await
            .map_err(|e| internal(&e))?
            .ok_or_else(|| refused(AcmeProblem::NoPanelName))?;
        let plan =
            AcmePlan::new(method, false, false).ok_or_else(|| refused(AcmeProblem::Method))?;
        let (chain, key) = self
            .obtain(user_id, &domain, "panel", plan, Target::Panel)
            .await?;
        self.install_panel_certificate(user_id, method, &domain, chain, key)
            .await?;
        Ok(DaemonResponse::Done)
    }

    /// A public name and its certificate in one step. A browser must never be
    /// left with a name that does not work, so a certificate that cannot be
    /// had puts back the name, certificate and renewal there were before.
    pub(super) async fn secure_panel(
        &self,
        user_id: i64,
        domain: DomainName,
        method: AcmeMethod,
    ) -> Outcome {
        let role = accounts::role_of(&self.pool, user_id)
            .await
            .map_err(|e| internal(&e))?;
        if role != Some(Role::Admin) {
            return Err(refused(AcmeProblem::NotAdmin));
        }
        let before = self.panel_domain().await.map_err(|e| internal(&e))?;
        if before.as_ref() == Some(&domain) {
            return self.issue_panel_letsencrypt(user_id, method).await;
        }
        let port = self.panel_port().await.map_err(|e| internal(&e))?;
        let renewal = store::panel_renewal(&self.pool)
            .await
            .map_err(|e| internal(&e))?;
        let files = CertBackup::take(&self.layout).map_err(|e| internal(&e))?;
        self.set_panel_access(PanelAccess {
            port,
            domain: Some(domain),
            certificate: Certificate::SelfSigned,
        })
        .await?;
        let issued = self.issue_panel_letsencrypt(user_id, method).await;
        if issued.is_ok() {
            files.discard().map_err(|e| internal(&e))?;
            return issued;
        }
        files.restore().map_err(|e| internal(&e))?;
        self.set_panel_access(PanelAccess {
            port,
            domain: before,
            certificate: Certificate::Keep,
        })
        .await?;
        if let Some(renewal) = renewal {
            store::set_panel_renewal(&self.pool, &renewal)
                .await
                .map_err(|e| internal(&e))?;
        }
        tracing::warn!("no certificate for the new panel name; the earlier access is back");
        issued
    }

    /// Checks, serves and remembers the certificate the panel was issued.
    async fn install_panel_certificate(
        &self,
        user_id: i64,
        method: AcmeMethod,
        domain: &DomainName,
        chain: ChainPem,
        key: PrivateKeyPem,
    ) -> Result<(), Refusal> {
        let _gate = self.gate.lock().await;
        // The name may have changed while Let's Encrypt was working.
        if self
            .panel_domain()
            .await
            .map_err(|e| internal(&e))?
            .as_ref()
            != Some(domain)
        {
            return Err(refused(AcmeProblem::NoPanelName));
        }
        let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
        let leaf = crate::certificates::check_staged(
            self.runner.as_ref(),
            &self.layout,
            "panel",
            domain,
            &chain,
            &key,
            now,
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "the panel's certificate was refused");
            (ErrorCode::Rejected, "ssl_name".to_owned())
        })?;
        let port = self.panel_port().await.map_err(|e| internal(&e))?;
        let own = self.own_addresses().await;
        panel_access::replace_certificate(
            self.runner.as_ref(),
            &self.layout,
            domain,
            chain.as_str(),
            key.expose(),
            port,
            &own,
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "OpenResty did not take the panel's new certificate");
            (ErrorCode::ConfigRejected, "ssl_config".to_owned())
        })?;
        let sealed =
            secrets::seal(&self.layout.secret_key, key.expose()).map_err(|e| internal(&e))?;
        store::set_panel_renewal(
            &self.pool,
            &store::PanelRenewal {
                user_id,
                method,
                domain: domain.to_string(),
                chain_pem: chain.as_str().to_owned(),
                key_enc: sealed,
                not_after: leaf.not_after,
                last_attempt: now,
                last_error: String::new(),
            },
        )
        .await
        .map_err(|e| internal(&e))?;
        store::note_panel_attempt(&self.pool, now, "")
            .await
            .map_err(|e| internal(&e))?;
        tracing::info!(fingerprint = %leaf.fingerprint, "the panel's certificate was replaced");
        Ok(())
    }

    /// Writes the panel's vhost (with the challenge location) again.
    async fn restore_panel_vhost_checked(&self) -> Result<(), Refusal> {
        let (Some(domain), port) = (
            self.panel_domain().await.map_err(|e| internal(&e))?,
            self.panel_port().await.map_err(|e| internal(&e))?,
        ) else {
            return Err(refused(AcmeProblem::NoPanelName));
        };
        let own = self.own_addresses().await;
        panel_access::apply_vhost(
            self.runner.as_ref(),
            &self.layout,
            Some(&domain),
            port,
            &own,
        )
        .await
        .map_err(|e| internal(&e))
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
        let panel = usize::from(self.renew_panel(now).await);
        due.len() + panel
    }

    /// Renews the panel's own certificate when it ends soon; whether one was
    /// tried.
    async fn renew_panel(&self, now: i64) -> bool {
        let renewal = match store::panel_renewal(&self.pool).await {
            Ok(Some(renewal)) => renewal,
            Ok(None) => return false,
            Err(error) => {
                tracing::error!(%error, "the panel's renewal could not be read");
                return false;
            }
        };
        let due = renewal.not_after < now + RENEW_DAYS * 86_400
            && renewal.last_attempt < now - RETRY_HOURS * 3_600;
        if !due {
            return false;
        }
        let reply = match self
            .issue_panel_letsencrypt(renewal.user_id, renewal.method)
            .await
        {
            Ok(_) => None,
            Err((_, code)) => Some(code),
        };
        let detail = match &reply {
            None => format!("{}: renewed", renewal.domain),
            Some(code) => format!("{}: {code}", renewal.domain),
        };
        if let Err(error) = audit::record(
            &self.pool,
            "system",
            "panel.ssl_renew",
            &detail,
            reply.is_none(),
        )
        .await
        {
            tracing::error!(%error, "renewal could not be written to the audit log");
        }
        if let Some(code) = &reply {
            tracing::warn!(code, "the panel's certificate renewal failed");
            if let Err(error) = store::note_panel_attempt(&self.pool, now, code).await {
                tracing::error!(%error, "renewal result could not be saved");
            }
            if let Err(error) = db::events::record(
                &self.pool,
                Severity::Warning,
                "letsencrypt",
                &format!(
                    "The panel's certificate for {} could not be renewed ({code})",
                    renewal.domain
                ),
                true,
            )
            .await
            {
                tracing::error!(%error, "renewal event could not be saved");
            }
        }
        true
    }

    /// Writes the panel's certificate files from `state.db` when they are
    /// missing or different, before its vhost is written again.
    pub(super) async fn restore_panel_certificate(&self) {
        let Ok(Some(renewal)) = store::panel_renewal(&self.pool).await else {
            return;
        };
        let Ok(Some(current)) = self.panel_domain().await else {
            return;
        };
        if current.as_str() != renewal.domain {
            return;
        }
        let Ok(key) = secrets::open(&self.layout.secret_key, &renewal.key_enc) else {
            tracing::error!("the panel's stored key could not be opened");
            return;
        };
        if panel_access::is_current(&self.layout, &renewal.chain_pem, &key) {
            return;
        }
        if let Err(error) = panel_access::write_files(&self.layout, &renewal.chain_pem, &key) {
            tracing::error!(%error, "the panel's certificate could not be written again");
        }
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
        match self.still_has_access(renewal.user_id, site_id).await {
            Ok(true) => {}
            Ok(false) => {
                if let Err(error) = store::clear_renewal(&self.pool, site_id).await {
                    tracing::error!(%error, %site_id, "renewal could not be cleared");
                }
                self.notifier()
                    .deliver_to_site(
                        site_id,
                        Severity::Warning,
                        "automatic certificate renewal is off: who set it up may no longer manage the site",
                        "sertifikanın otomatik yenilemesi kapatıldı: kuran hesap artık siteyi yönetemiyor olabilir",
                    )
                    .await;
                return;
            }
            Err(error) => {
                tracing::error!(%error, %site_id, "the renewal's account could not be checked");
                return;
            }
        }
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
        // Tried again every few hours; the same failure is told once.
        let told = format!("told_renewal_{site_id}");
        if reply.is_none() {
            self.notifier().once(&told, "").await;
        }
        if let Some(code) = &reply {
            tracing::warn!(%site_id, code, "certificate renewal failed");
            if let Err(error) = store::note_attempt(&self.pool, site_id, now, code).await {
                tracing::error!(%error, "renewal result could not be saved");
            }
            if self.notifier().once(&told, code).await {
                self.notifier()
                    .deliver_to_site(
                        site_id,
                        Severity::Warning,
                        &format!("the certificate could not be renewed ({code})"),
                        &format!("SSL sertifikası yenilenemedi ({code})"),
                    )
                    .await;
            }
        }
    }
}
