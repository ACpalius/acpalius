//! Turns a request into work: load the site from `state.db`, apply, answer.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use acpalius_core::db::{self, DbError, config, panel};
use acpalius_core::files::FileAction;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::SiteStatus;
use acpalius_core::service_settings::{OPENRESTY_SETTING, REDIS_SETTING};
use acpalius_core::validation::{SiteId, SiteUser};
use sqlx::sqlite::SqlitePool;
use tokio::io::AsyncRead;
use tokio::sync::Mutex;

use crate::cache::RedisProvisioner;
use crate::cage::CageProvisioner;
use crate::files::{Helper, SiteRef, owner};
use crate::ipc_server::{FileReply, Handler};
use crate::layout::Layout;
use crate::metrics::{INTERVAL_SECS, Sampler};
use crate::server::ServerConfigurator;
use crate::system::CommandRunner;
use crate::varnish::Varnish;
use crate::watchdog::Watchdog;
use crate::watchdog::notify::Notifier;
use crate::webserver::{ApplyError, VhostWriter};

#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("file operation failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown job type or malformed payload")]
    BadJob,
    #[error("database change failed: {0}")]
    Database(ApplyError),
}

impl Failure {
    /// What the unprivileged caller may learn. Details stay in the daemon log.
    fn public(&self) -> (ErrorCode, String) {
        match self {
            Self::Db(DbError::NotFound) => (ErrorCode::NotFound, "site not found".into()),
            Self::Apply(error @ ApplyError::Unsupported(_)) => {
                (ErrorCode::Unsupported, error.to_string())
            }
            Self::Apply(ApplyError::Rejected { tool, output }) => {
                let mut message = format!("{tool} rejected the new configuration");
                // The line that names the mistake in an edited vhost.
                if let Some(line) = output.lines().find(|line| line.contains("[emerg]")) {
                    message.push_str(": ");
                    message.extend(line.chars().take(300));
                }
                (ErrorCode::ConfigRejected, message)
            }
            // The administrator edited this text and needs to know what is wrong.
            Self::Apply(error @ ApplyError::Vhost(_)) => {
                (ErrorCode::ConfigRejected, error.to_string())
            }
            Self::BadJob => (ErrorCode::Unsupported, self.to_string()),
            Self::Database(_) => (
                ErrorCode::Internal,
                "the database server refused the change; see the daemon log".into(),
            ),
            Self::Db(_) | Self::Apply(_) | Self::Io(_) => {
                (ErrorCode::Internal, "internal daemon error".into())
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Target {
    Vhost,
    Cage,
}

pub struct Dispatcher<R> {
    pool: SqlitePool,
    layout: Arc<Layout>,
    /// Held for each IPC apply and each job, so they never touch the same
    /// files at once.
    gate: Mutex<()>,
    vhosts: VhostWriter<R>,
    cages: CageProvisioner<R>,
    cron: crate::cron::CronManager<R>,
    redis: RedisProvisioner<R>,
    varnish: Varnish<R>,
    sampler: std::sync::Mutex<Sampler>,
    /// The last disk and database sizes of each site, and when they were read.
    /// When the root password was last guessed wrong, newest last.
    root_failures: std::sync::Mutex<std::collections::VecDeque<Instant>>,
    /// Sites whose files are being counted right now.
    counting: tokio::sync::Semaphore,
    stats_cache: std::sync::Mutex<
        std::collections::HashMap<SiteId, (Instant, acpalius_core::metrics::SiteStats)>,
    >,
    runner: Arc<R>,
    server: ServerConfigurator<R>,
    helper: Helper,
    cloudflare: Arc<dyn crate::dns::Transport>,
    acme: Arc<dyn crate::acme::Http>,
    backups: crate::backup::Backups<R>,
    malware: crate::malware::Scanner<R>,
    php_versions: crate::php_versions::Versions<R>,
    /// How the newest Let's Encrypt order of each site is going.
    acme_progress:
        std::sync::Mutex<std::collections::HashMap<SiteId, acpalius_core::acme::AcmeProgress>>,
    /// When Let's Encrypt last refused a site: its limits are shared by the
    /// whole server, so the next order waits.
    acme_failed: std::sync::Mutex<std::collections::HashMap<SiteId, Instant>>,
    /// Sites a WordPress install or update is running for. Site code runs in
    /// those, so they hold no lock the rest of the server waits on.
    wordpress_busy: std::sync::Mutex<std::collections::HashSet<SiteId>>,
    /// File transfers running now, by site.
    transfers: Transfers,
    /// The latest download of each site into its folder.
    fetches: fetch::Fetches,
}

type Transfers = Arc<std::sync::Mutex<std::collections::HashMap<SiteId, usize>>>;

/// Fewer than the socket's connections, so requests still get through.
const MAX_TRANSFERS: usize = 20;
const MAX_SITE_TRANSFERS: usize = 8;

/// One running transfer of a site.
struct Transfer {
    running: Transfers,
    site: SiteId,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if let Ok(mut running) = self.running.lock()
            && let Some(count) = running.get_mut(&self.site)
        {
            *count = count.saturating_sub(1);
        }
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    pub fn new(pool: SqlitePool, layout: Layout, runner: R) -> Self {
        let layout = Arc::new(layout);
        let runner = Arc::new(runner);
        Self {
            pool: pool.clone(),
            layout: layout.clone(),
            gate: Mutex::new(()),
            vhosts: VhostWriter::new(layout.clone(), runner.clone()),
            cages: CageProvisioner::new(layout.clone(), runner.clone(), pool.clone()),
            cron: crate::cron::CronManager::new(layout.clone(), runner.clone()),
            redis: RedisProvisioner::new(layout.clone(), runner.clone()),
            varnish: Varnish::new(layout.clone(), runner.clone()),
            sampler: std::sync::Mutex::new(Sampler::new(layout.root.clone())),
            root_failures: std::sync::Mutex::default(),
            stats_cache: std::sync::Mutex::default(),
            counting: tokio::sync::Semaphore::new(stats::AT_ONCE),
            runner: runner.clone(),
            backups: crate::backup::Backups::new(pool.clone(), layout.clone(), runner.clone()),
            malware: crate::malware::Scanner::new(pool.clone(), layout.clone(), runner.clone()),
            php_versions: crate::php_versions::Versions::new(
                pool.clone(),
                layout.clone(),
                runner.clone(),
            ),
            server: ServerConfigurator::new(layout, runner),
            helper: Helper::default(),
            acme_progress: std::sync::Mutex::default(),
            acme_failed: std::sync::Mutex::default(),
            wordpress_busy: std::sync::Mutex::default(),
            transfers: Transfers::default(),
            fetches: fetch::Fetches::default(),
            cloudflare: Arc::new(crate::dns::Http),
            acme: Arc::new(crate::acme::Network),
        }
    }

    /// Replaces how Cloudflare is reached.
    pub fn with_cloudflare(mut self, transport: Arc<dyn crate::dns::Transport>) -> Self {
        self.cloudflare = transport;
        self
    }

    /// Replaces how Let's Encrypt is reached.
    pub fn with_acme(mut self, http: Arc<dyn crate::acme::Http>) -> Self {
        self.acme = http;
        self
    }

    /// Replaces how file operations are started.
    pub fn with_helper(mut self, helper: Helper) -> Self {
        self.helper = helper;
        self
    }

    fn notifier(&self) -> Notifier {
        Notifier::new(self.pool.clone(), self.server.layout().secret_key.clone())
    }

    /// Watches services and disk until `shutdown` resolves.
    pub async fn watch(&self, shutdown: impl Future<Output = ()>) {
        Watchdog::new(self.pool.clone(), self.layout.clone(), self.runner.clone())
            .run(&self.gate, shutdown)
            .await;
    }

    async fn run(&self, target: Target, site_id: SiteId) -> Result<(), Failure> {
        let _gate = self.gate.lock().await;
        let site = db::get_site(&self.pool, site_id).await?;
        let config = config::site_config(&self.pool, site_id).await?;
        match target {
            Target::Vhost => {
                self.vhosts.apply(&site, &config).await?;
            }
            Target::Cage => self.cages.apply(&site, &config.php).await?,
        }
        Ok(())
    }

    /// Samples the server every few seconds until `shutdown` resolves.
    pub async fn sample(&self, shutdown: impl Future<Output = ()>) {
        let started = Instant::now();
        let mut ticker = tokio::time::interval(Duration::from_secs(INTERVAL_SECS));
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                _ = ticker.tick() => {}
            }
            let sites = match panel::list_sites(&self.pool).await {
                Ok(sites) => sites
                    .into_iter()
                    .map(|site| (site.id, site.site_user))
                    .collect::<Vec<_>>(),
                Err(error) => {
                    tracing::warn!(%error, "sampling without the site list");
                    Vec::new()
                }
            };
            let at_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if let Ok(mut sampler) = self.sampler.lock() {
                sampler.sample(unix_now(), at_ms, &sites);
            }
        }
    }

    /// Reads what the sampler holds. Nothing here waits for jobs.
    fn measured(&self, read: impl FnOnce(&Sampler) -> DaemonResponse) -> DaemonResponse {
        match self.sampler.lock() {
            Ok(sampler) => read(&sampler),
            Err(_) => DaemonResponse::Error {
                code: ErrorCode::Internal,
                message: "the metrics are unavailable".into(),
            },
        }
    }

    async fn apply_server_config(&self) -> DaemonResponse {
        // Its own unit and directory; a failure must not keep sites offline.
        let varnish_used = panel::list_sites(&self.pool)
            .await
            .is_ok_and(|sites| sites.iter().any(|site| site.varnish_enabled));
        if let Err(error) = self.varnish.prepare(varnish_used).await {
            tracing::error!(%error, "Varnish could not be set up");
        }

        let users = match self.site_users(None).await {
            Ok(users) => users,
            Err(error) => {
                tracing::error!(%error, "cannot read site users for sshd");
                let (code, message) = error.public();
                return DaemonResponse::Error { code, message };
            }
        };
        // What the administrator set; `state.db` is the source of the file.
        let openresty = self.stored_settings(OPENRESTY_SETTING).await;
        self.server.use_openresty_settings(openresty).await;
        // The sites' Redis configs are rewritten by `heal` when they differ.
        self.redis
            .use_settings(self.stored_settings(REDIS_SETTING).await);
        match self.server.apply(&users).await {
            Ok(()) => {
                self.restore_panel_certificate().await;
                self.restore_panel_vhost().await;
                self.restore_db_manager().await;
                self.restore_ftp().await;
                self.restore_firewall().await;
                self.restore_egress().await;
                tracing::info!("applied server configuration");
                DaemonResponse::ServerConfigured
            }
            Err(error) => {
                tracing::error!(%error, "server configuration failed");
                // The rules do not survive a restart, whatever else failed.
                self.restore_firewall().await;
                self.restore_egress().await;
                let (code, message) = Failure::from(error).public();
                DaemonResponse::Error { code, message }
            }
        }
    }

    pub async fn restore_php_config(&self) -> Result<(), crate::php_config::PhpConfigError> {
        let _gate = self.gate.lock().await;
        crate::php_config::restore(&self.pool, &self.layout, self.runner.as_ref()).await
    }

    async fn apply(&self, target: Target, site_id: SiteId) -> DaemonResponse {
        match self.run(target, site_id).await {
            Ok(()) => {
                tracing::info!(%site_id, ?target, "applied");
                DaemonResponse::Applied { site_id }
            }
            Err(error) => {
                tracing::error!(%site_id, ?target, %error, "apply failed");
                let (code, message) = error.public();
                DaemonResponse::Error { code, message }
            }
        }
    }

    async fn site_users(&self, excluding: Option<SiteId>) -> Result<Vec<SiteUser>, Failure> {
        Ok(panel::list_sites(&self.pool)
            .await?
            .into_iter()
            .filter(|site| {
                Some(site.id) != excluding
                    && matches!(site.status, SiteStatus::Active | SiteStatus::Suspended)
            })
            .map(|site| site.site_user)
            .collect())
    }

    async fn sync_site_users(&self, excluding: Option<SiteId>) -> Result<(), Failure> {
        let users = self.site_users(excluding).await?;
        self.server.apply_site_users(&users).await?;
        Ok(())
    }
}

impl<R: CommandRunner> Handler for Dispatcher<R> {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        match request {
            DaemonRequest::Ping => DaemonResponse::Pong {
                version: env!("CARGO_PKG_VERSION").into(),
            },
            DaemonRequest::ApplyVhost { site_id } => self.apply(Target::Vhost, site_id).await,
            DaemonRequest::ApplyCage { site_id } => self.apply(Target::Cage, site_id).await,
            DaemonRequest::CronStatus { site_id } => answer(self.cron_status(site_id).await),
            DaemonRequest::CronLog { site_id, job } => answer(self.cron_log(site_id, job).await),
            DaemonRequest::CronCheck { site_id, script } => {
                answer(self.cron_check(site_id, &script).await)
            }
            DaemonRequest::CfSslGet { user_id, site_id } => {
                answer(self.cf_ssl_get(user_id, site_id).await)
            }
            DaemonRequest::CfSslSet {
                user_id,
                site_id,
                mode,
            } => answer(self.cf_ssl_set(user_id, site_id, mode).await),
            DaemonRequest::IssueOriginCertificate {
                user_id,
                site_id,
                validity,
            } => answer(
                self.issue_origin_certificate(user_id, site_id, validity)
                    .await,
            ),
            DaemonRequest::IssueLetsEncrypt {
                user_id,
                site_id,
                plan,
            } => answer(self.issue_letsencrypt(user_id, site_id, plan).await),
            DaemonRequest::LetsEncryptProgress { site_id } => DaemonResponse::LetsEncryptProgress {
                progress: self.acme_progress_of(site_id),
            },
            DaemonRequest::IssuePanelLetsEncrypt { user_id, method } => {
                answer(self.issue_panel_letsencrypt(user_id, method).await)
            }
            DaemonRequest::SecurePanel {
                user_id,
                domain,
                method,
            } => answer(self.secure_panel(user_id, domain, method).await),
            DaemonRequest::SetAcmeStaging { enabled } => {
                answer(self.set_acme_staging(enabled).await)
            }
            DaemonRequest::DnsList { user_id, site_id } => {
                answer(self.dns_list(user_id, site_id).await)
            }
            DaemonRequest::DnsSave {
                user_id,
                site_id,
                record_id,
                record,
            } => answer(self.dns_save(user_id, site_id, record_id, record).await),
            DaemonRequest::DnsDelete {
                user_id,
                site_id,
                record_id,
            } => answer(self.dns_delete(user_id, site_id, record_id).await),
            DaemonRequest::DnsProxy {
                user_id,
                site_id,
                record_id,
                proxied,
            } => answer(self.dns_proxy(user_id, site_id, record_id, proxied).await),
            DaemonRequest::InstallCertificate {
                site_id,
                chain,
                key,
            } => answer(self.install_certificate(site_id, chain, key).await),
            DaemonRequest::RemoveCertificate { site_id } => {
                answer(self.remove_certificate(site_id).await)
            }
            DaemonRequest::SetForceHttps { site_id, enabled } => {
                answer(self.set_force_https(site_id, enabled).await)
            }
            DaemonRequest::ApplyServerConfig => self.apply_server_config().await,
            DaemonRequest::RebuildAll => self.rebuild_all().await,
            DaemonRequest::SystemInfo => self.measured(|sampler| DaemonResponse::SystemInfo {
                info: sampler.system(),
            }),
            DaemonRequest::Metrics { range } => self.measured(|sampler| DaemonResponse::Metrics {
                metrics: sampler.metrics(range, unix_now()),
            }),
            DaemonRequest::CagePressure => self.measured(|sampler| DaemonResponse::CagePressure {
                cages: sampler.pressures(),
            }),
            DaemonRequest::SiteUsage { site_id } => {
                self.measured(|sampler| DaemonResponse::SiteUsage {
                    usage: sampler.site_usage(site_id),
                })
            }
            DaemonRequest::SiteMetrics { site_id, range } => {
                self.measured(|sampler| DaemonResponse::SiteMetrics {
                    metrics: sampler.site_metrics(site_id, range, unix_now()),
                })
            }
            DaemonRequest::SiteStats { site_id, fresh } => {
                match self.site_stats(site_id, fresh).await {
                    Ok(response) => response,
                    Err(error) => {
                        let (code, message) = error.public();
                        DaemonResponse::Error { code, message }
                    }
                }
            }
            DaemonRequest::Processes => self.measured(|sampler| DaemonResponse::Processes {
                processes: sampler.processes(),
            }),
            DaemonRequest::Services => answer(self.services().await),
            DaemonRequest::ControlService { service, action } => {
                answer(self.control_service(service, action).await)
            }
            DaemonRequest::SignalProcess { pid, started } => {
                answer(self.signal_process(pid, started))
            }
            DaemonRequest::ApplyDbProfile { profile } => answer(self.apply_profile(profile).await),
            DaemonRequest::PhpConfiguration { version } => {
                answer(self.php_configuration(version).await)
            }
            DaemonRequest::SetPhpCustomIni {
                version,
                custom_ini,
            } => answer(self.set_php_custom_ini(version, custom_ini).await),
            DaemonRequest::SetPhpExtension {
                version,
                extension,
                enabled,
            } => answer(self.set_php_extension(version, extension, enabled).await),
            DaemonRequest::SetMariadbSettings { settings } => {
                answer(self.set_mariadb_settings(settings).await)
            }
            DaemonRequest::SetPostgresqlSettings { settings } => {
                answer(self.set_postgresql_settings(settings).await)
            }
            DaemonRequest::SetRedisSettings { settings } => {
                answer(self.set_redis_settings(settings).await)
            }
            DaemonRequest::SetOpenrestySettings { settings } => {
                answer(self.set_openresty_settings(settings).await)
            }
            DaemonRequest::SetHostname { hostname } => answer(self.set_hostname(hostname).await),
            DaemonRequest::SetTimezone { timezone } => answer(self.set_timezone(timezone).await),
            DaemonRequest::FirewallStatus => answer(self.firewall_status().await),
            DaemonRequest::SetDbManager { enabled, tool } => {
                answer(self.set_db_manager(enabled, tool).await)
            }
            DaemonRequest::ResetDbAdmin { engine } => answer(self.reset_db_admin(engine).await),
            DaemonRequest::OpenDbManager {
                site_id,
                database_id,
            } => answer(self.open_db_manager(site_id, database_id).await),
            DaemonRequest::WordpressLogin { site_id } => {
                answer(self.wordpress_login(site_id).await)
            }
            DaemonRequest::WordpressUpdate { site_id } => {
                answer(self.wordpress_update(site_id).await)
            }
            DaemonRequest::ServerImport { action } => answer(self.server_import(action).await),
            DaemonRequest::Runs { action } => answer(self.runs(action).await),
            DaemonRequest::Fetch { action } => answer(self.fetch(action).await),
            DaemonRequest::WarmCache { site_id } => answer(self.warm_cache(site_id).await),
            DaemonRequest::InstallApp { site_id, install } => {
                answer(self.install_app(site_id, install).await)
            }
            DaemonRequest::InstallWordpress { site_id, install } => {
                answer(self.install_wordpress(site_id, install).await)
            }
            DaemonRequest::SetBackupSettings { settings, secrets } => {
                answer(self.set_backup_settings(&settings, &secrets).await)
            }
            DaemonRequest::TestBackupTarget { target } => {
                answer(self.test_backup_target(target).await)
            }
            DaemonRequest::SetFtp { enabled, limits } => {
                answer(self.set_ftp(enabled, limits).await)
            }
            DaemonRequest::VerifyRootLogin { password } => {
                answer(self.verify_root_login(&password).await)
            }
            DaemonRequest::ConfirmFirewall => answer(self.confirm_firewall().await),
            DaemonRequest::Update { action } => answer(self.update(action).await),
            DaemonRequest::Packages { action } => answer(self.packages(action).await),
            DaemonRequest::SetResolver { resolver } => answer(self.set_resolver(resolver).await),
            DaemonRequest::Fix { fix } => answer(self.host_fix(fix).await),
            DaemonRequest::Cleanup { action } => answer(self.cleanup(action).await),
            DaemonRequest::ManageFirewall { change } => answer(self.manage_firewall(change).await),
            DaemonRequest::SetFirewallPolicy { policy } => {
                answer(self.set_firewall_policy(policy).await)
            }
            DaemonRequest::CrowdsecStatus => answer(self.crowdsec_status().await),
            DaemonRequest::SetCrowdsecSettings { settings } => {
                answer(self.set_crowdsec_settings(settings).await)
            }
            DaemonRequest::BanAddress { ban } => answer(self.ban_address(ban).await),
            DaemonRequest::Unban { address } => answer(self.unban(address).await),
            DaemonRequest::CrowdsecLookup { address } => {
                answer(self.crowdsec_lookup(address).await)
            }
            DaemonRequest::Reboot { hard } => answer(self.reboot(hard).await),
            DaemonRequest::CrowdsecPower { enabled } => answer(self.crowdsec_power(enabled).await),
            DaemonRequest::TrustAddress { address } => answer(self.trust_address(address).await),
            DaemonRequest::RevokeAdmin => answer(self.revoke_admin().await),
            DaemonRequest::SetPanelAccess { access } => answer(self.set_panel_access(access).await),
            DaemonRequest::SetCloudflareToken { user_id, token } => {
                answer(self.set_cloudflare_token(user_id, token).await)
            }
            DaemonRequest::SetNotification { target } => {
                answer(self.set_notification(target).await)
            }
            DaemonRequest::RemoveNotification { channel } => {
                answer(self.remove_notification(channel).await)
            }
            DaemonRequest::TestNotification { channel } => {
                answer(self.test_notification(channel).await)
            }
            // Served by `files`, which gets the bytes too.
            DaemonRequest::Files { .. } => DaemonResponse::Error {
                code: ErrorCode::BadRequest,
                message: "invalid request".into(),
            },
        }
    }

    fn transfer_slot(&self, site_id: SiteId) -> Option<crate::ipc_server::Slot> {
        let mut running = self.transfers.lock().ok()?;
        let all: usize = running.values().sum();
        let count = running.entry(site_id).or_insert(0);
        if all >= MAX_TRANSFERS || *count >= MAX_SITE_TRANSFERS {
            return None;
        }
        *count += 1;
        Some(Box::new(Transfer {
            running: self.transfers.clone(),
            site: site_id,
        }))
    }

    async fn files(
        &self,
        site_id: SiteId,
        action: FileAction,
        body: &mut (dyn AsyncRead + Unpin + Send),
        body_len: u64,
    ) -> FileReply {
        // No gate: a long upload must not hold back the other sites' jobs.
        let site = match db::get_site(&self.pool, site_id).await {
            Ok(site) => site,
            Err(error) => {
                tracing::warn!(%site_id, %error, "file request refused");
                let (code, message) = Failure::from(error).public();
                return FileReply::Failed { code, message };
            }
        };
        // Before that the name may be somebody else's account.
        if !matches!(site.status, SiteStatus::Active | SiteStatus::Suspended) {
            return FileReply::Failed {
                code: ErrorCode::Refused,
                message: "the site is not set up".into(),
            };
        }
        if !action.reads_only() {
            tracing::info!(%site_id, ?action, "file change");
        }
        let site_dir = self.layout.site_dir(&site.site_user);
        if let FileAction::Repair { paths, recursive } = &action {
            return self
                .repair_owner(&site.site_user, &site_dir, paths, *recursive)
                .await;
        }
        // The web server's logs are root's own; the PHP logs are read below as
        // the site's user, by the helper.
        if let FileAction::Log { request } = &action
            && request.source.is_web_server()
        {
            return self.read_web_log(site_id, request).await;
        }
        if let FileAction::LogClear { source } = &action
            && source.is_web_server()
        {
            let folder = std::path::PathBuf::from(self.layout.web_log_dir(site_id));
            let source = *source;
            let done =
                tokio::task::spawn_blocking(move || crate::files::logs::clear(&folder, source))
                    .await;
            return match done {
                Ok(Ok(())) => FileReply::Done {
                    body: Box::new(std::io::Cursor::new(Vec::new())),
                    len: 0,
                },
                _ => FileReply::Failed {
                    code: ErrorCode::Internal,
                    message: "the log could not be cleared".into(),
                },
            };
        }
        let php = format!("/usr/bin/php{}", site.php_version.as_str());
        self.helper
            .run(
                &SiteRef {
                    id: site_id,
                    user: &site.site_user,
                    dir: &site_dir,
                    php: Some(&php),
                },
                action,
                body,
                body_len,
            )
            .await
    }
}

impl<R: CommandRunner> Dispatcher<R> {
    /// The end of OpenResty's access or error log of a site. The folder is
    /// root's and outside the site; the file is opened without following a
    /// link and must be a regular file.
    async fn read_web_log(
        &self,
        site_id: SiteId,
        request: &acpalius_core::logs::LogRequest,
    ) -> FileReply {
        let folder = std::path::PathBuf::from(self.layout.web_log_dir(site_id));
        let request = request.clone();
        let read =
            tokio::task::spawn_blocking(move || crate::files::logs::read(&folder, &request)).await;
        match read {
            Ok(Ok(text)) => {
                let bytes = text.into_bytes();
                FileReply::Done {
                    len: bytes.len() as u64,
                    body: Box::new(std::io::Cursor::new(bytes)),
                }
            }
            Ok(Err(error)) => {
                use crate::files::ops::FileError;
                let code = match error {
                    FileError::NotFound => ErrorCode::NotFound,
                    FileError::Refused(_) => ErrorCode::Refused,
                    FileError::Exists | FileError::Io(_) => ErrorCode::Internal,
                };
                tracing::warn!(%site_id, %error, "web log not read");
                FileReply::Failed {
                    code,
                    message: error.to_string(),
                }
            }
            Err(error) => {
                tracing::error!(%error, "web log reader stopped");
                FileReply::Failed {
                    code: ErrorCode::Internal,
                    message: "the log could not be read".into(),
                }
            }
        }
    }

    /// The one file operation that runs as root; see `files::owner`.
    async fn repair_owner(
        &self,
        user: &SiteUser,
        site_dir: &str,
        paths: &[acpalius_core::files::FilePath],
        recursive: bool,
    ) -> FileReply {
        let refused = |message: &str| FileReply::Failed {
            code: ErrorCode::Refused,
            message: message.into(),
        };
        let output = match self.runner.run("getent", &["passwd", user.as_str()]).await {
            Ok(output) if output.success => output,
            _ => return refused("the site account was not found"),
        };
        let Some(owner) = owner::Owner::from_passwd(&output.stdout, user.as_str(), site_dir) else {
            return refused("that account was not made by ACpalius");
        };
        let (dir, paths) = (std::path::PathBuf::from(site_dir), paths.to_vec());
        let joined =
            tokio::task::spawn_blocking(move || owner::repair(&dir, owner, &paths, recursive))
                .await;
        let report = match joined {
            Ok(Ok(report)) => report,
            Ok(Err(error)) => {
                tracing::warn!(%error, "ownership repair failed");
                return refused(&error.to_string());
            }
            Err(error) => {
                tracing::error!(%error, "ownership repair stopped");
                return FileReply::Failed {
                    code: ErrorCode::Internal,
                    message: "the repair could not run".into(),
                };
            }
        };
        tracing::info!(site = %user, changed = report.changed, skipped = report.skipped, "ownership repaired");
        let bytes = serde_json::to_vec(&report).unwrap_or_default();
        let len = bytes.len() as u64;
        FileReply::Done {
            len,
            body: Box::new(std::io::Cursor::new(bytes)),
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Either side of an admin request is already an answer.
fn answer(outcome: Result<DaemonResponse, (ErrorCode, String)>) -> DaemonResponse {
    outcome.unwrap_or_else(|(code, message)| DaemonResponse::Error { code, message })
}

mod admin;
mod apps;
mod backups;
mod certificates;
mod cfssl;
mod cleanup;
mod copy;
mod cron;
mod dbmanager;
mod dns;
mod fetch;
mod ftp;
mod heal;
mod hostfix;
mod jobs;
mod letsencrypt;
mod migrate;
mod packages;
mod rebuild;
mod resolver;
mod rootlogin;
mod runs;
mod stats;
mod update;
mod warm;
pub(crate) use update::newer;
mod wordpress;

#[cfg(test)]
mod tests;
