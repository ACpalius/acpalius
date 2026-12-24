//! The requests of the Admin Area: services, the server's identity, firewall,
//! the panel's own address and what is sent to other services. The daemon
//! writes `state.db` only after the server accepted a change.

use std::fmt::Display;
use std::net::IpAddr;

use acpalius_core::admin::{
    Banned, Certificate, Channel, CrowdsecStatus, FIREWALL_SETTING, FirewallChange, FirewallStatus,
    Hostname, NotifyTarget, PANEL_DOMAIN_SETTING, PANEL_PORT_SETTING, PanelAccess, PhpExtension,
    PortRule, Secret, ServiceAction, ServiceRef, Timezone,
};
use acpalius_core::crowdsec_policy::{CROWDSEC_SETTING, CrowdsecSettings, ManualBan};
use acpalius_core::db::events::Severity;
use acpalius_core::db::{
    DbError, accounts, cloudflare, config, firewall as rules, panel, services as site_services,
};
use acpalius_core::firewall_policy::{FIREWALL_POLICY_SETTING, FirewallPolicy};
use acpalius_core::ipc::{DaemonResponse, ErrorCode};
use acpalius_core::models::{DbEngine, Profile, SiteStatus};
use acpalius_core::php::PhpIni;
use acpalius_core::service_settings::{
    MARIADB_SETTING, MariadbSettings, OPENRESTY_SETTING, OpenrestySettings, POSTGRESQL_SETTING,
    PostgresqlSettings, REDIS_SETTING, RedisSettings,
};
use acpalius_core::validation::{DomainName, ValidationError};
use serde::{Serialize, de::DeserializeOwned};

use super::Dispatcher;
use crate::control::{self, ControlError};
use crate::outbound::Notice;
use crate::panel_access::{self, DEFAULT_PORT, PanelError};
use crate::php_config::{self, PhpConfigError};
use crate::system::CommandRunner;
use crate::webserver::ApplyError;
use crate::{crowdsec, firewall, host, optimizer, outbound, secrets, services, watchdog};

/// What a request came to: the answer, or why it was refused.
pub(super) type Outcome = Result<DaemonResponse, (ErrorCode, String)>;

/// Details go to the daemon log; the panel learns the kind of failure.
pub(super) fn internal(what: &str) -> impl Fn(&dyn Display) -> (ErrorCode, String) + '_ {
    move |error| {
        tracing::error!(%error, "{what} failed");
        (ErrorCode::Internal, "internal daemon error".into())
    }
}

fn refused(code: ErrorCode, what: &str, error: &dyn Display) -> (ErrorCode, String) {
    tracing::warn!(%error, "{what} refused");
    (code, error.to_string())
}

fn php_failure(what: &str, error: PhpConfigError) -> (ErrorCode, String) {
    tracing::error!(%error, "{what} failed");
    match error {
        PhpConfigError::NotInstalled(_) | PhpConfigError::ExtensionNotInstalled => (
            ErrorCode::Unsupported,
            "PHP or the selected extension is not installed".into(),
        ),
        PhpConfigError::Rejected(message) => (ErrorCode::PhpConfigRejected, message),
        PhpConfigError::Validation(_) => (ErrorCode::BadRequest, "invalid PHP setting".into()),
        _ => (ErrorCode::Internal, "internal daemon error".into()),
    }
}

/// A service that did not take the administrator's settings.
fn service_failure(what: &str, error: ApplyError) -> (ErrorCode, String) {
    tracing::warn!(%error, "{what} failed");
    match error {
        ApplyError::Unsupported(_) => (ErrorCode::Unsupported, error.to_string()),
        ApplyError::Rejected { tool, .. } => (
            ErrorCode::ServiceConfigRejected,
            format!("{tool} rejected the new settings"),
        ),
        ApplyError::Activation(_) => (
            ErrorCode::ServiceConfigRejected,
            "the service did not start with the new settings; the old ones are back".into(),
        ),
        _ => (ErrorCode::Internal, "internal daemon error".into()),
    }
}

fn controlled(what: &str, error: ControlError) -> (ErrorCode, String) {
    match error {
        ControlError::Unknown | ControlError::Gone => refused(ErrorCode::NotFound, what, &error),
        ControlError::Refused => refused(ErrorCode::Refused, what, &error),
        ControlError::Apply(_) | ControlError::Io(_) => internal(what)(&error),
    }
}

/// The addresses of the server's interfaces, from `ip -o addr show`.
fn interface_addresses(printed: &str) -> Vec<IpAddr> {
    printed
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            fields.find(|field| *field == "inet" || *field == "inet6")?;
            let address: IpAddr = fields.next()?.split('/').next()?.parse().ok()?;
            (!address.is_loopback()).then_some(address)
        })
        .collect()
}

const FIREWALL_PENDING: &str = "firewall_pending";
const CONFIRM_SECS: u64 = 60;

#[derive(serde::Serialize, serde::Deserialize)]
struct PendingFirewall {
    /// The stored policy text from before; empty for none.
    policy: String,
    was_on: bool,
    deadline: u64,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl<R: CommandRunner> Dispatcher<R> {
    pub(super) async fn setting(&self, name: &str) -> Result<Option<String>, DbError> {
        config::setting(&self.pool, name).await
    }

    pub(super) async fn store(&self, name: &str, value: &str) -> Result<(), DbError> {
        config::set_setting(&self.pool, name, value).await
    }

    pub(super) async fn panel_domain(&self) -> Result<Option<DomainName>, DbError> {
        // Written by this daemon, but the panel can write the file: checked.
        Ok(self
            .setting(PANEL_DOMAIN_SETTING)
            .await?
            .and_then(|name| DomainName::parse(&name).ok()))
    }

    pub(super) async fn panel_port(&self) -> Result<u16, DbError> {
        Ok(self
            .setting(PANEL_PORT_SETTING)
            .await?
            .and_then(|port| port.parse().ok())
            .unwrap_or(DEFAULT_PORT))
    }

    /// The panel's port is open to everyone while the panel has no domain, so
    /// turning the firewall on cannot lock the administrator out of it.
    async fn with_panel_port(&self, mut open: Vec<PortRule>) -> Vec<PortRule> {
        if self.ftp_on().await {
            let tcp = acpalius_core::admin::Protocol::Tcp;
            let (low, high) = acpalius_core::ftp::PASSIVE_PORTS;
            for port in std::iter::once(acpalius_core::ftp::FTP_PORT).chain(low..=high) {
                open.push(PortRule {
                    port,
                    protocol: tcp,
                });
            }
            open.sort();
            open.dedup();
        }
        if self.db_manager_on().await {
            open.push(PortRule {
                port: acpalius_core::admin::DB_MANAGER_PORT,
                protocol: acpalius_core::admin::Protocol::Tcp,
            });
            open.sort();
            open.dedup();
        }
        if let (Ok(None), Ok(port)) = (self.panel_domain().await, self.panel_port().await) {
            open.push(PortRule {
                port,
                protocol: acpalius_core::admin::Protocol::Tcp,
            });
            open.sort();
            open.dedup();
        }
        open
    }

    pub(super) async fn own_addresses(&self) -> Vec<IpAddr> {
        match self.runner.run("ip", &["-o", "addr", "show"]).await {
            Ok(output) => interface_addresses(&output.stdout),
            Err(error) => {
                tracing::warn!(%error, "cannot list the server's addresses");
                Vec::new()
            }
        }
    }

    pub(super) async fn services(&self) -> Outcome {
        let fail = internal("service list");
        let sites = panel::list_sites(&self.pool).await.map_err(|e| fail(&e))?;
        let named = self.panel_domain().await.map_err(|e| fail(&e))?.is_some();
        let services = control::list(self.runner.as_ref(), self.server.layout(), &sites, named)
            .await
            .map_err(|error| controlled("service list", error))?;
        Ok(DaemonResponse::Services { services })
    }

    pub(super) async fn control_service(
        &self,
        service: ServiceRef,
        action: ServiceAction,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("service control");
        let sites = panel::list_sites(&self.pool).await.map_err(|e| fail(&e))?;
        let named = self.panel_domain().await.map_err(|e| fail(&e))?.is_some();
        if service == ServiceRef::PureFtpd
            && matches!(action, ServiceAction::Start | ServiceAction::Restart)
        {
            self.prepare_ftp_start().await?;
        }
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        control::control(runner, layout, &sites, named, service, action)
            .await
            .map_err(|error| controlled("service control", error))?;
        // A service stopped here is meant to stay stopped.
        let stop = action == ServiceAction::Stop;
        if (stop || matches!(action, ServiceAction::Start | ServiceAction::Restart))
            && let Some((_, unit)) = control::known(layout, &sites)
                .into_iter()
                .find(|(known, _)| *known == service)
        {
            watchdog::set_paused(&self.pool, &unit, stop)
                .await
                .map_err(|e| fail(&e))?;
        }
        tracing::info!(
            service = service.code(),
            action = action.as_str(),
            "service controlled"
        );
        Ok(DaemonResponse::Done)
    }

    pub(super) fn signal_process(&self, pid: u32, started: u64) -> Outcome {
        control::terminate(&self.server.layout().root, pid, started)
            .map_err(|error| controlled("process signal", error))?;
        tracing::info!(pid, "process asked to end");
        Ok(DaemonResponse::Done)
    }

    /// What was stored under `name`, or the defaults when it is missing or
    /// no longer valid (the panel can write the file, so it is checked).
    pub(super) async fn stored_settings<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        match self.setting(name).await {
            Ok(Some(value)) => serde_json::from_str(&value).unwrap_or_else(|error| {
                tracing::warn!(%error, setting = name, "stored settings are invalid; using defaults");
                T::default()
            }),
            Ok(None) => T::default(),
            Err(error) => {
                tracing::warn!(%error, setting = name, "cannot read stored settings; using defaults");
                T::default()
            }
        }
    }

    async fn store_settings<T: Serialize>(&self, name: &str, settings: &T) -> Result<(), DbError> {
        let value = serde_json::to_string(settings)
            .map_err(|_| DbError::Corrupt(ValidationError::Unsupported("settings")))?;
        self.store(name, &value).await
    }

    pub(super) async fn set_mariadb_settings(&self, settings: MariadbSettings) -> Outcome {
        let _gate = self.gate.lock().await;
        if services::engine_units(self.server.layout(), DbEngine::Mariadb).is_empty() {
            return Err((ErrorCode::Unsupported, "MariaDB is not installed".into()));
        }
        // Nothing chosen yet: the same default the Databases page suggests.
        let profile = self
            .setting("performance_profile")
            .await
            .map_err(|e| internal("MariaDB settings")(&e))?
            .and_then(|name| Profile::parse(&name).ok())
            .unwrap_or(Profile::Balanced);
        optimizer::apply_mariadb(
            self.runner.as_ref(),
            self.server.layout(),
            profile,
            &settings,
        )
        .await
        .map_err(|error| service_failure("MariaDB settings", error))?;
        self.store_settings(MARIADB_SETTING, &settings)
            .await
            .map_err(|e| internal("MariaDB settings")(&e))?;
        tracing::info!("MariaDB settings applied");
        Ok(DaemonResponse::Done)
    }

    /// Writes MariaDB's file again from `state.db` when it is gone. A file
    /// that exists is left alone, so MariaDB is not restarted on every start.
    pub async fn restore_mariadb_settings(&self) -> Result<(), ApplyError> {
        let _gate = self.gate.lock().await;
        let layout = self.server.layout();
        let stored = self.setting(MARIADB_SETTING).await.ok().flatten();
        if stored.is_none()
            || layout.mariadb_conf.exists()
            || services::engine_units(layout, DbEngine::Mariadb).is_empty()
        {
            return Ok(());
        }
        let settings: MariadbSettings = self.stored_settings(MARIADB_SETTING).await;
        let profile = self
            .setting("performance_profile")
            .await
            .ok()
            .flatten()
            .and_then(|name| Profile::parse(&name).ok())
            .unwrap_or(Profile::Balanced);
        optimizer::apply_mariadb(self.runner.as_ref(), layout, profile, &settings).await?;
        tracing::info!("MariaDB settings restored from state.db");
        Ok(())
    }

    /// The profile in force; the one the Databases page suggests when none
    /// was chosen yet.
    async fn current_profile(&self) -> Profile {
        self.setting("performance_profile")
            .await
            .ok()
            .flatten()
            .and_then(|name| Profile::parse(&name).ok())
            .unwrap_or(Profile::Balanced)
    }

    pub(super) async fn set_postgresql_settings(&self, settings: PostgresqlSettings) -> Outcome {
        let _gate = self.gate.lock().await;
        if services::postgresql_versions(self.server.layout()).is_empty() {
            return Err((ErrorCode::Unsupported, "PostgreSQL is not installed".into()));
        }
        let profile = self.current_profile().await;
        optimizer::apply_postgresql(
            self.runner.as_ref(),
            self.server.layout(),
            profile,
            &settings,
        )
        .await
        .map_err(|error| service_failure("PostgreSQL settings", error))?;
        self.store_settings(POSTGRESQL_SETTING, &settings)
            .await
            .map_err(|e| internal("PostgreSQL settings")(&e))?;
        tracing::info!("PostgreSQL settings applied");
        Ok(DaemonResponse::Done)
    }

    /// Writes the drop-ins again from `state.db` when one is gone. Drop-ins
    /// that exist are left alone, so PostgreSQL is not restarted on every start.
    pub async fn restore_postgresql_settings(&self) -> Result<(), ApplyError> {
        let _gate = self.gate.lock().await;
        let layout = self.server.layout();
        let missing = services::postgresql_versions(layout).iter().any(|version| {
            !layout
                .postgresql_etc
                .join(format!("{version}/main/conf.d/99-acpalius.conf"))
                .exists()
        });
        if !missing
            || self
                .setting(POSTGRESQL_SETTING)
                .await
                .ok()
                .flatten()
                .is_none()
        {
            return Ok(());
        }
        let settings: PostgresqlSettings = self.stored_settings(POSTGRESQL_SETTING).await;
        let profile = self.current_profile().await;
        optimizer::apply_postgresql(self.runner.as_ref(), layout, profile, &settings).await?;
        tracing::info!("PostgreSQL settings restored from state.db");
        Ok(())
    }

    /// Redis of every site that has one gets the new config and a restart. If
    /// one site's Redis does not come back, the sites done so far get the
    /// old settings again.
    pub(super) async fn set_redis_settings(&self, settings: RedisSettings) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("Redis settings");
        let sites: Vec<_> = panel::list_sites(&self.pool)
            .await
            .map_err(|e| fail(&e))?
            .into_iter()
            .filter(|site| {
                site.redis_enabled
                    && matches!(site.status, SiteStatus::Active | SiteStatus::Suspended)
            })
            .collect();
        let previous = self.redis.settings();
        self.redis.use_settings(settings.clone());
        for (done, site) in sites.iter().enumerate() {
            let memory = site_services::redis_memory_mb(&self.pool, site.id)
                .await
                .map_err(|e| fail(&e))?;
            if let Err(error) = self.redis.apply(site, memory).await {
                self.redis.use_settings(previous.clone());
                for earlier in &sites[..done] {
                    let restored =
                        match site_services::redis_memory_mb(&self.pool, earlier.id).await {
                            Ok(memory) => self.redis.apply(earlier, memory).await.is_ok(),
                            Err(_) => false,
                        };
                    if !restored {
                        tracing::error!(site_id = %earlier.id, "Redis settings not put back");
                    }
                }
                return Err(service_failure("Redis settings", error));
            }
        }
        self.store_settings(REDIS_SETTING, &settings)
            .await
            .map_err(|e| fail(&e))?;
        tracing::info!(sites = sites.len(), "Redis settings applied");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn set_openresty_settings(&self, settings: OpenrestySettings) -> Outcome {
        let _gate = self.gate.lock().await;
        self.server
            .set_openresty_settings(settings.clone())
            .await
            .map_err(|error| service_failure("OpenResty settings", error))?;
        self.store_settings(OPENRESTY_SETTING, &settings)
            .await
            .map_err(|e| internal("OpenResty settings")(&e))?;
        tracing::info!("OpenResty settings applied");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn apply_profile(&self, profile: Profile) -> Outcome {
        let _gate = self.gate.lock().await;
        let settings = optimizer::EngineSettings {
            mariadb: self.stored_settings(MARIADB_SETTING).await,
            postgresql: self.stored_settings(POSTGRESQL_SETTING).await,
        };
        optimizer::apply(
            self.runner.as_ref(),
            self.server.layout(),
            profile,
            &settings,
        )
        .await
        .map_err(|error| {
            let failure = super::Failure::from(error);
            tracing::error!(error = %failure, "profile failed");
            failure.public()
        })?;
        self.store("performance_profile", profile.as_str())
            .await
            .map_err(|e| internal("profile")(&e))?;
        tracing::info!(profile = profile.as_str(), "database settings applied");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn php_configuration(
        &self,
        version: acpalius_core::models::PhpVersion,
    ) -> Outcome {
        php_config::configuration(&self.pool, self.server.layout(), version)
            .await
            .map(|configuration| DaemonResponse::PhpConfiguration { configuration })
            .map_err(|error| php_failure("PHP configuration read", error))
    }

    pub(super) async fn set_php_custom_ini(
        &self,
        version: acpalius_core::models::PhpVersion,
        custom_ini: Option<PhpIni>,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        php_config::set_custom_ini(
            &self.pool,
            self.server.layout(),
            self.runner.as_ref(),
            version,
            custom_ini,
        )
        .await
        .map(|()| {
            tracing::info!(php_version = version.as_str(), "PHP custom INI updated");
            DaemonResponse::Done
        })
        .map_err(|error| php_failure("PHP custom INI update", error))
    }

    pub(super) async fn set_php_extension(
        &self,
        version: acpalius_core::models::PhpVersion,
        extension: PhpExtension,
        enabled: bool,
    ) -> Outcome {
        let _gate = self.gate.lock().await;
        php_config::set_extension(
            &self.pool,
            self.server.layout(),
            self.runner.as_ref(),
            version,
            extension.clone(),
            enabled,
        )
        .await
        .map(|()| {
            tracing::info!(
                php_version = version.as_str(),
                extension = extension.as_str(),
                enabled,
                "PHP extension state updated"
            );
            DaemonResponse::Done
        })
        .map_err(|error| php_failure("PHP extension update", error))
    }

    pub(super) async fn set_hostname(&self, hostname: Hostname) -> Outcome {
        let _gate = self.gate.lock().await;
        host::set_hostname(self.runner.as_ref(), self.server.layout(), &hostname)
            .await
            .map_err(|e| internal("hostname change")(&e))?;
        tracing::info!(%hostname, "hostname changed");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn set_timezone(&self, zone: Timezone) -> Outcome {
        let _gate = self.gate.lock().await;
        host::set_timezone(self.runner.as_ref(), self.server.layout(), &zone)
            .await
            .map_err(|e| internal("time zone change")(&e))?;
        tracing::info!(%zone, "time zone changed");
        Ok(DaemonResponse::Done)
    }

    async fn firewall_on(&self) -> Result<bool, DbError> {
        Ok(self.setting(FIREWALL_SETTING).await?.as_deref() == Some("1"))
    }

    /// The stored configuration; the basic preset when there is none, or when
    /// the stored text is not valid any more.
    async fn firewall_policy(&self) -> FirewallPolicy {
        match self.setting(FIREWALL_POLICY_SETTING).await {
            Ok(Some(text)) if !text.is_empty() => {
                serde_json::from_str(&text).unwrap_or_else(|error| {
                    tracing::error!(%error, "the stored firewall policy is not valid");
                    FirewallPolicy::default()
                })
            }
            Ok(_) => FirewallPolicy::default(),
            Err(error) => {
                tracing::error!(%error, "cannot read the firewall policy");
                FirewallPolicy::default()
            }
        }
    }

    pub(super) async fn set_firewall_policy(&self, policy: FirewallPolicy) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("firewall policy");
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        if !firewall::available(layout) {
            return Err((ErrorCode::Unsupported, "nftables is not installed".into()));
        }
        if self.firewall_on().await.map_err(|e| fail(&e))? {
            let open = rules::rules(&self.pool).await.map_err(|e| fail(&e))?;
            let open = self.with_panel_port(open).await;
            firewall::enable(runner, layout, &open, &policy)
                .await
                .map_err(|e| fail(&e))?;
            self.await_confirmation(true).await.map_err(|e| fail(&e))?;
        }
        // Recorded only now that the server took it.
        let text = serde_json::to_string(&policy).map_err(|e| fail(&e))?;
        self.store(FIREWALL_POLICY_SETTING, &text)
            .await
            .map_err(|e| fail(&e))?;
        tracing::info!(preset = ?policy.current_preset(), rules = policy.rules().len(), "firewall policy changed");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn firewall_status(&self) -> Outcome {
        let fail = internal("firewall status");
        Ok(DaemonResponse::Firewall {
            status: FirewallStatus {
                available: firewall::available(self.server.layout()),
                enabled: self.firewall_on().await.map_err(|e| fail(&e))?,
                fixed: self
                    .with_panel_port(firewall::fixed(self.runner.as_ref()).await)
                    .await,
                rules: rules::rules(&self.pool).await.map_err(|e| fail(&e))?,
                policy: self.firewall_policy().await,
                confirm_secs: self
                    .pending_firewall()
                    .await
                    .map(|pending| pending.deadline.saturating_sub(now())),
            },
        })
    }

    pub(super) async fn manage_firewall(&self, change: FirewallChange) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("firewall change");
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        if !firewall::available(layout) {
            return Err((ErrorCode::Unsupported, "nftables is not installed".into()));
        }
        let mut open = rules::rules(&self.pool).await.map_err(|e| fail(&e))?;
        let on = self.firewall_on().await.map_err(|e| fail(&e))?;
        match change {
            FirewallChange::Enable => {}
            FirewallChange::Disable => {
                firewall::disable(runner, layout)
                    .await
                    .map_err(|e| fail(&e))?;
                self.store(FIREWALL_SETTING, "")
                    .await
                    .map_err(|e| fail(&e))?;
                return Ok(DaemonResponse::Done);
            }
            FirewallChange::Open { rule } => {
                if firewall::fixed(runner).await.contains(&rule) || open.contains(&rule) {
                    return Err((ErrorCode::Conflict, "that port is already open".into()));
                }
                open.push(rule);
            }
            FirewallChange::Close { rule } => {
                // SSH and the web are not among the rules, so they stay.
                if !open.contains(&rule) {
                    return Err((ErrorCode::Refused, "that port cannot be closed".into()));
                }
                open.retain(|kept| *kept != rule);
            }
        }
        if on || change == FirewallChange::Enable {
            let policy = self.firewall_policy().await;
            let open = self.with_panel_port(open).await;
            firewall::enable(runner, layout, &open, &policy)
                .await
                .map_err(|e| fail(&e))?;
        }
        if change == FirewallChange::Enable && !on {
            self.await_confirmation(false).await.map_err(|e| fail(&e))?;
        }
        // Recorded only now that the server took it.
        let stored = match change {
            FirewallChange::Enable => self.store(FIREWALL_SETTING, "1").await,
            FirewallChange::Open { rule } => rules::open(&self.pool, rule).await,
            FirewallChange::Close { rule } => rules::close(&self.pool, rule).await,
            FirewallChange::Disable => Ok(()),
        };
        stored.map_err(|e| fail(&e))?;
        tracing::info!(?change, "firewall changed");
        Ok(DaemonResponse::Done)
    }

    async fn pending_firewall(&self) -> Option<PendingFirewall> {
        let text = self.setting(FIREWALL_PENDING).await.ok()??;
        serde_json::from_str(&text).ok()
    }

    /// Remembers what was there before, so an administrator who locked
    /// themselves out gets it back. Called before the new setting is stored.
    async fn await_confirmation(&self, was_on: bool) -> Result<(), DbError> {
        // A second change keeps the last state that was ever confirmed.
        let pending = match self.pending_firewall().await {
            Some(pending) => PendingFirewall {
                deadline: now() + CONFIRM_SECS,
                ..pending
            },
            None => PendingFirewall {
                policy: self
                    .setting(FIREWALL_POLICY_SETTING)
                    .await?
                    .unwrap_or_default(),
                was_on,
                deadline: now() + CONFIRM_SECS,
            },
        };
        let text = serde_json::to_string(&pending).unwrap_or_default();
        self.store(FIREWALL_PENDING, &text).await
    }

    pub(super) async fn confirm_firewall(&self) -> Outcome {
        let _gate = self.gate.lock().await;
        self.store(FIREWALL_PENDING, "")
            .await
            .map_err(|e| internal("firewall confirmation")(&e))?;
        Ok(DaemonResponse::Done)
    }

    /// Takes an unconfirmed change back once its time is up.
    pub async fn revert_firewall(&self, now: u64) {
        let _gate = self.gate.lock().await;
        let Some(pending) = self.pending_firewall().await else {
            return;
        };
        if now < pending.deadline {
            return;
        }
        if let Err(reason) = self.take_firewall_back(&pending).await {
            tracing::error!(%reason, "cannot take the firewall change back");
            return;
        }
        tracing::warn!("unconfirmed firewall change taken back");
    }

    async fn take_firewall_back(&self, pending: &PendingFirewall) -> Result<(), String> {
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        let said = |e: &dyn std::fmt::Display| e.to_string();
        self.store(FIREWALL_POLICY_SETTING, &pending.policy)
            .await
            .map_err(|e| said(&e))?;
        if pending.was_on {
            let open = rules::rules(&self.pool).await.map_err(|e| said(&e))?;
            let open = self.with_panel_port(open).await;
            let policy = self.firewall_policy().await;
            firewall::enable(runner, layout, &open, &policy)
                .await
                .map_err(|e| said(&e))?;
        } else {
            firewall::disable(runner, layout)
                .await
                .map_err(|e| said(&e))?;
            self.store(FIREWALL_SETTING, "")
                .await
                .map_err(|e| said(&e))?;
        }
        self.store(FIREWALL_PENDING, "").await.map_err(|e| said(&e))
    }

    pub(super) async fn crowdsec_status(&self) -> Outcome {
        let mut status = crowdsec::status(self.runner.as_ref(), self.server.layout())
            .await
            .map_err(|e| internal("CrowdSec status")(&e))?;
        status.settings = self.stored_settings(CROWDSEC_SETTING).await;
        Ok(DaemonResponse::Crowdsec { status })
    }

    pub(super) async fn set_crowdsec_settings(&self, settings: CrowdsecSettings) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("CrowdSec settings");
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        if !crowdsec::installed(layout) {
            return Err((ErrorCode::Unsupported, "CrowdSec is not installed".into()));
        }
        crowdsec::apply(runner, layout, &settings)
            .await
            .map_err(|e| {
                // Logged in full; the person is told what CrowdSec said.
                fail(&e);
                (ErrorCode::Rejected, e.to_string())
            })?;
        // Recorded only now that CrowdSec took it.
        self.store_settings(CROWDSEC_SETTING, &settings)
            .await
            .map_err(|e| fail(&e))?;
        tracing::info!(
            ban_hours = settings.ban_hours(),
            collections = settings.collections().len(),
            whitelist = settings.whitelist().len(),
            "CrowdSec settings changed"
        );
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn crowdsec_lookup(&self, address: Banned) -> Outcome {
        if !crowdsec::installed(self.server.layout()) {
            return Err((ErrorCode::Unsupported, "CrowdSec is not installed".into()));
        }
        let decisions = crowdsec::lookup(self.runner.as_ref(), &address)
            .await
            .map_err(|e| internal("ban lookup")(&e))?;
        let status = CrowdsecStatus {
            installed: true,
            running: true,
            decisions,
            settings: CrowdsecSettings::default(),
        };
        Ok(DaemonResponse::Crowdsec { status })
    }

    pub(super) async fn reboot(&self, hard: bool) -> Outcome {
        // After the answer has gone out: the connection dies with the server.
        let mut args = vec!["--quiet", "--on-active=3s", "systemctl", "reboot"];
        if hard {
            args.push("--force");
        }
        let started = self
            .runner
            .run("systemd-run", &args)
            .await
            .map_err(|e| internal("reboot")(&e))?;
        if !started.success {
            return Err((
                ErrorCode::Internal,
                "the restart could not be scheduled".into(),
            ));
        }
        tracing::warn!(hard, "the server is restarting");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn crowdsec_power(&self, enabled: bool) -> Outcome {
        if !crowdsec::installed(self.server.layout()) {
            return Err((ErrorCode::Unsupported, "CrowdSec is not installed".into()));
        }
        crowdsec::power(self.runner.as_ref(), enabled)
            .await
            .map_err(|e| internal("CrowdSec power")(&e))?;
        tracing::info!(enabled, "CrowdSec switched");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn ban_address(&self, ban: ManualBan) -> Outcome {
        if !crowdsec::installed(self.server.layout()) {
            return Err((ErrorCode::Unsupported, "CrowdSec is not installed".into()));
        }
        let settings: CrowdsecSettings = self.stored_settings(CROWDSEC_SETTING).await;
        // A whitelisted network is never banned, by hand or otherwise.
        if settings
            .whitelist()
            .iter()
            .any(|net| net.overlaps(ban.source()))
        {
            return Err((
                ErrorCode::Conflict,
                "that address is on the whitelist".into(),
            ));
        }
        crowdsec::ban(self.runner.as_ref(), &ban)
            .await
            .map_err(|e| internal("ban")(&e))?;
        tracing::info!(address = %ban.source(), hours = ban.hours(), "address banned");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn trust_address(&self, address: std::net::IpAddr) -> Outcome {
        let _gate = self.gate.lock().await;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| internal("clock")(&e))?
            .as_secs();
        crowdsec::trust(self.runner.as_ref(), self.server.layout(), address, now)
            .await
            .map_err(|e| internal("administrator address")(&e))?;
        Ok(DaemonResponse::Done)
    }

    /// The database administrator's password and the sign-in addresses kept
    /// out of the bans do not outlive the administrator they were given to.
    pub(super) async fn revoke_admin(&self) -> Outcome {
        let _gate = self.gate.lock().await;
        self.lock_db_admin().await;
        crowdsec::forget_admins(self.runner.as_ref(), self.server.layout())
            .await
            .map_err(|e| internal("administrator addresses")(&e))?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn unban(&self, address: Banned) -> Outcome {
        crowdsec::unban(self.runner.as_ref(), &address)
            .await
            .map_err(|e| internal("unban")(&e))?;
        tracing::info!(%address, "ban lifted");
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn set_panel_access(&self, access: PanelAccess) -> Outcome {
        let _gate = self.gate.lock().await;
        let fail = internal("panel access");
        if let Some(domain) = &access.domain
            && acpalius_core::db::access::name_of_a_site(&self.pool, domain)
                .await
                .map_err(|e| fail(&e))?
        {
            return Err((ErrorCode::Conflict, "a site has that name".into()));
        }
        let current = self.panel_port().await.map_err(|e| fail(&e))?;
        let own = self.own_addresses().await;
        panel_access::apply(
            self.runner.as_ref(),
            self.server.layout(),
            current,
            access.port,
            access.domain.as_ref(),
            &access.certificate,
            &own,
        )
        .await
        .map_err(|error| match error {
            PanelError::PortTaken => refused(ErrorCode::Conflict, "panel access", &error),
            PanelError::Certificate => refused(ErrorCode::ConfigRejected, "panel access", &error),
            PanelError::Apply(_) | PanelError::Io(_) => fail(&error),
        })?;
        let domain = access.domain.as_ref().map_or("", |domain| domain.as_str());
        // A certificate brought by hand, or a changed name, is no longer one
        // the daemon renews.
        let renewed = acpalius_core::db::acme::panel_renewal(&self.pool)
            .await
            .map_err(|e| fail(&e))?;
        if let Some(renewed) = renewed
            && (!matches!(access.certificate, Certificate::Keep) || renewed.domain != domain)
        {
            acpalius_core::db::acme::clear_panel_renewal(&self.pool)
                .await
                .map_err(|e| fail(&e))?;
        }
        self.store(PANEL_DOMAIN_SETTING, domain)
            .await
            .map_err(|e| fail(&e))?;
        self.store(PANEL_PORT_SETTING, &access.port.to_string())
            .await
            .map_err(|e| fail(&e))?;
        // Whether the panel's port is open follows whether it has a domain.
        self.restore_firewall().await;
        // The manager sits behind the panel's HTTPS address once it has one.
        self.restore_db_manager().await;
        tracing::info!(port = access.port, domain, "panel access changed");
        Ok(DaemonResponse::Done)
    }

    /// Writes the panel's vhost again from `state.db`.
    pub(super) async fn restore_panel_vhost(&self) {
        let (Ok(Some(domain)), Ok(port)) = (self.panel_domain().await, self.panel_port().await)
        else {
            return;
        };
        let own = self.own_addresses().await;
        let (runner, layout) = (self.runner.as_ref(), self.server.layout());
        if let Err(error) =
            panel_access::apply_vhost(runner, layout, Some(&domain), port, &own).await
        {
            tracing::error!(%error, "the panel's vhost could not be restored");
        }
    }

    /// Loads the firewall again after a restart, if it was on.
    pub(super) async fn restore_firewall(&self) {
        let (Ok(true), Ok(open)) = (self.firewall_on().await, rules::rules(&self.pool).await)
        else {
            return;
        };
        let policy = self.firewall_policy().await;
        let open = self.with_panel_port(open).await;
        if let Err(error) =
            firewall::enable(self.runner.as_ref(), self.server.layout(), &open, &policy).await
        {
            tracing::error!(%error, "the firewall could not be restored");
        }
    }

    pub(super) async fn set_cloudflare_token(
        &self,
        user_id: i64,
        token: Option<Secret>,
    ) -> Outcome {
        let fail = internal("Cloudflare token");
        let known = accounts::user_exists(&self.pool, user_id)
            .await
            .map_err(|e| fail(&e))?;
        if !known {
            return Err(refused(
                ErrorCode::Rejected,
                "Cloudflare token",
                &"unknown account",
            ));
        }
        match token {
            Some(token) => {
                outbound::verify_cloudflare(&token)
                    .await
                    .map_err(|error| refused(ErrorCode::Rejected, "Cloudflare token", &error))?;
                let sealed = secrets::seal(&self.server.layout().secret_key, token.expose())
                    .map_err(|e| fail(&e))?;
                let chars: Vec<char> = token.expose().chars().collect();
                let hint: String = chars[chars.len().saturating_sub(4)..].iter().collect();
                cloudflare::save(&self.pool, user_id, &sealed, &hint)
                    .await
                    .map_err(|e| fail(&e))?;
            }
            None => cloudflare::remove(&self.pool, user_id)
                .await
                .map_err(|e| fail(&e))?,
        }
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn set_notification(&self, target: NotifyTarget) -> Outcome {
        let fail = internal("notification");
        let text = serde_json::to_string(&target).map_err(|e| fail(&e))?;
        let sealed =
            secrets::seal(&self.server.layout().secret_key, &text).map_err(|e| fail(&e))?;
        self.store(target.channel().setting(), &sealed)
            .await
            .map_err(|e| fail(&e))?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn remove_notification(&self, channel: Channel) -> Outcome {
        self.store(channel.setting(), "")
            .await
            .map_err(|e| internal("notification")(&e))?;
        Ok(DaemonResponse::Done)
    }

    pub(super) async fn test_notification(&self, channel: Channel) -> Outcome {
        let target = self
            .notifier()
            .target(channel)
            .await
            .ok_or((ErrorCode::NotFound, "that channel is not set up".into()))?;
        let notice = Notice {
            severity: Severity::Info,
            title: "ACpalius: test".into(),
            text: "This is a test message from the panel.".into(),
        };
        outbound::notify(&target, &notice)
            .await
            .map_err(|error| refused(ErrorCode::Rejected, "test message", &error))?;
        Ok(DaemonResponse::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_addresses_are_read_without_loopback() {
        let printed = "1: lo    inet 127.0.0.1/8 scope host lo\n\
            2: eth0    inet 172.29.60.174/20 brd 172.29.63.255 scope global eth0\n\
            2: eth0    inet6 fe80::215:5dff:fe00:1/64 scope link\n";
        let found = interface_addresses(printed);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].to_string(), "172.29.60.174");
    }
}
