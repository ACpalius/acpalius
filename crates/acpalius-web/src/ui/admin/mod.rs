//! The Admin Area: what concerns the whole server rather than one site. Every
//! change of the server goes to the daemon as one typed request and is noted
//! in the audit log.

use std::time::Duration;

use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::metrics::SystemInfo;
use axum::Router;
use axum::http::HeaderMap;
use axum::response::Redirect;
use axum::routing::{get, post};

use super::{Page, redirect};
use crate::audit;
use crate::auth::session::CurrentUser;
use crate::i18n::{self, Texts};
use crate::installed::Installed;
use crate::ipc_client;
use crate::state::AppState;

mod backups;
mod cleanup;
mod databases;
mod events;
mod ftp;
mod guard;
mod health;
mod instance;
mod isolation;
mod mariadb;
mod migrate;
mod openresty;
mod php;
mod php_versions;
mod postgresql;
mod redis;
mod roles;
mod runs;
mod security;
mod server;
mod settings;
mod tools;
mod tweaks;
mod updates;
mod users;
mod wall;

/// Longest the panel waits for something that only reads.
const LOOK_WAIT: Duration = Duration::from_secs(10);
/// Longest a restart or a new configuration may take.
const CHANGE_WAIT: Duration = Duration::from_secs(3 * 60);

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/admin",
            get(|_: CurrentUser| async { Redirect::to("/admin/instance") }),
        )
        .route("/admin/instance", get(instance::page))
        .route("/admin/server/reputation", post(server::reputation))
        .route("/admin/instance/processes", get(instance::processes))
        .route("/admin/instance/service", post(instance::control))
        .route("/admin/instance/signal", post(instance::signal))
        .route("/admin/instance/reboot", post(instance::reboot))
        .route("/admin/tools", get(tools::page))
        .route("/admin/cleanup", get(cleanup::page).post(cleanup::run))
        .route("/admin/health", get(health::page))
        .route("/admin/isolation", get(isolation::page))
        .route("/admin/isolation/profiles", post(isolation::create))
        .route(
            "/admin/isolation/profiles/{id}/update",
            post(isolation::update),
        )
        .route(
            "/admin/isolation/profiles/{id}/delete",
            post(isolation::delete),
        )
        .route(
            "/admin/isolation/sites/{id}/profile",
            post(isolation::assign),
        )
        .route(
            "/admin/isolation/sites/{id}/limits",
            post(isolation::site_limits),
        )
        .route("/admin/isolation/accounts/{id}", post(isolation::account))
        .route("/admin/health/dismiss", post(health::dismiss))
        .route("/admin/health/fix", post(health::fix))
        .route("/admin/settings/dns", post(settings::dns))
        .route(updates::PAGE, get(updates::page))
        .route("/admin/updates/panel", post(updates::panel))
        .route("/admin/updates/packages", post(updates::upgrade))
        .route("/admin/updates/refresh", post(updates::refresh))
        .route("/admin/updates/install", post(updates::install))
        .route(migrate::PAGE, get(migrate::page).post(migrate::start))
        .route("/admin/runs/{kind}/{id}", get(runs::show))
        .route("/admin/runs/{kind}/{id}/download", get(runs::download))
        .route("/admin/runs/{kind}/{id}/delete", post(runs::delete))
        .route("/admin/migrate/fingerprint", post(migrate::fingerprint))
        .route("/admin/migrate/scan", post(migrate::scan))
        .route("/admin/migrate/scan/status", get(migrate::scan_status))
        .route("/admin/migrate/progress", get(migrate::progress))
        .route("/admin/migrate/skip", post(migrate::skip))
        .route("/admin/migrate/cancel", post(migrate::cancel))
        // Service Settings, part of Instance: one page per service.
        .route(
            "/admin/instance/settings",
            get(|_: CurrentUser| async { Redirect::to(php::PAGE) }),
        )
        .route(php::PAGE, get(php::page))
        .route(
            "/admin/instance/settings/php/preset",
            post(php::apply_preset),
        )
        .route(
            "/admin/instance/settings/php/custom",
            post(php::save_custom),
        )
        .route(
            "/admin/instance/settings/php/fields",
            post(php::save_fields),
        )
        .route(
            "/admin/instance/settings/php/reset",
            post(php::reset_custom),
        )
        .route(
            "/admin/instance/settings/php/extension",
            post(php::set_extension),
        )
        .route(
            "/admin/instance/settings/php/version/install",
            post(php_versions::install),
        )
        .route(
            "/admin/instance/settings/php/version/remove",
            post(php_versions::remove),
        )
        .route(
            "/admin/instance/settings/php/version/active",
            post(php_versions::set_active),
        )
        .route(mariadb::PAGE, get(mariadb::page))
        .route(
            "/admin/instance/settings/mariadb/tweaks",
            post(mariadb::tweaks),
        )
        .route(
            "/admin/instance/settings/mariadb/tweaks/reset",
            post(mariadb::tweaks_reset),
        )
        .route("/admin/instance/settings/mariadb/save", post(mariadb::save))
        .route(
            "/admin/instance/settings/mariadb/reset",
            post(mariadb::reset),
        )
        .route(postgresql::PAGE, get(postgresql::page))
        .route(
            "/admin/instance/settings/postgresql/tweaks",
            post(postgresql::tweaks),
        )
        .route(
            "/admin/instance/settings/postgresql/tweaks/reset",
            post(postgresql::tweaks_reset),
        )
        .route(
            "/admin/instance/settings/postgresql/save",
            post(postgresql::save),
        )
        .route(
            "/admin/instance/settings/postgresql/reset",
            post(postgresql::reset),
        )
        .route(redis::PAGE, get(redis::page))
        .route("/admin/instance/settings/redis/tweaks", post(redis::tweaks))
        .route(
            "/admin/instance/settings/redis/tweaks/reset",
            post(redis::tweaks_reset),
        )
        .route("/admin/instance/settings/redis/save", post(redis::save))
        .route("/admin/instance/settings/redis/reset", post(redis::reset))
        .route(ftp::PAGE, get(ftp::page))
        .route(openresty::PAGE, get(openresty::page))
        .route(
            "/admin/instance/settings/openresty/tweaks",
            post(openresty::tweaks),
        )
        .route(
            "/admin/instance/settings/openresty/tweaks/reset",
            post(openresty::tweaks_reset),
        )
        .route(
            "/admin/instance/settings/openresty/save",
            post(openresty::save),
        )
        .route(
            "/admin/instance/settings/openresty/reset",
            post(openresty::reset),
        )
        .route("/admin/databases", get(databases::page))
        .route("/admin/databases/service", post(databases::control))
        .route("/admin/databases/profile", post(databases::apply_profile))
        .route("/admin/databases/manager", post(databases::manager))
        .route("/admin/dbmanager-auth", get(databases::manager_auth))
        .route("/admin/databases/admin-login", post(databases::admin_login))
        .route("/admin/roles", get(roles::page).post(roles::create))
        .route("/admin/roles/{id}", post(roles::save))
        .route("/admin/roles/{id}/delete", post(roles::delete))
        .route("/admin/users", get(users::page).post(users::create))
        .route("/admin/users/site-search", get(users::site_search))
        .route("/admin/users/password", post(users::change_password))
        .route("/admin/users/{id}/delete", post(users::delete))
        .route("/admin/users/{id}/access", post(users::change_access))
        .route("/admin/security", security::page(""))
        .route(
            "/admin/security/firewall",
            security::page("firewall").post(security::firewall),
        )
        .route(
            "/admin/security/root-login",
            security::page("root-login").post(security::root_login),
        )
        .route("/admin/security/crowdsec", security::page("crowdsec"))
        .route("/admin/security/malware", security::page("malware"))
        .route("/admin/security/two-factor", security::page("two-factor"))
        .route("/admin/security/api-keys", security::page("api-keys"))
        .route(
            "/admin/security/firewall/confirm",
            post(security::confirm_firewall),
        )
        .route("/admin/security/firewall/policy", post(wall::policy))
        .route("/admin/security/firewall/rule", post(wall::add_rule))
        .route(
            "/admin/security/firewall/rule/delete",
            post(wall::delete_rule),
        )
        .route("/admin/security/crowdsec/settings", post(guard::save))
        .route("/admin/security/crowdsec/ban", post(guard::ban))
        .route("/admin/security/crowdsec/power", post(guard::power))
        .route("/admin/security/crowdsec/whitelist", post(guard::whitelist))
        .route("/admin/security/unban", post(security::unban))
        .route("/admin/events", get(events::page))
        .route("/admin/events/recent", get(events::recent))
        .route("/admin/server", get(server::page))
        .route("/admin/events/audit.csv", get(events::audit_csv))
        .route("/admin/events/read", post(events::mark_read))
        .route("/admin/events/resolve", post(events::resolve))
        .route("/admin/backups", get(backups::page))
        .route("/admin/backups/settings", post(backups::save))
        .route("/admin/backups/test", post(backups::test))
        .route("/admin/backups/policy/{id}", post(backups::save_policy))
        .route(
            "/admin/settings",
            get(settings::page).post(settings::save_address),
        )
        .route("/admin/settings/hostname", post(settings::hostname))
        .route("/admin/settings/timezone", post(settings::timezone))
        .route("/admin/settings/panel", post(settings::panel))
        .route("/admin/settings/pointing", get(super::pointing::typed))
        .route("/admin/settings/acme", post(settings::acme))
        .route("/admin/settings/ftp", post(settings::ftp))
        .route("/admin/settings/panel/secure", post(settings::secure_panel))
        .route(
            "/admin/settings/panel/letsencrypt",
            post(settings::panel_letsencrypt),
        )
        .route("/admin/settings/notify", post(settings::notify))
        .route("/admin/settings/notify/test", post(settings::test))
        .route("/admin/settings/notify/remove", post(settings::remove))
        .route("/account", get(users::account_page))
        .route("/account/password", post(users::change_password))
        .route("/account/cloudflare", post(users::cloudflare))
        .route("/account/email", post(users::own_email))
        .route("/security/2fa/start", post(security::start))
        .route("/security/2fa/confirm", post(security::confirm))
        .route("/security/2fa/disable", post(security::disable))
        .route("/api-keys", post(security::create_api_key))
        .route("/api-keys/{id}/delete", post(security::delete_api_key))
}

/// The line about the server above every page of the area.
struct Band {
    info: SystemInfo,
}

/// What every page of the area has.
struct Frame {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
    /// The last change went through.
    done: bool,
    installed: Installed,
    server: Option<Band>,
    /// Background jobs waiting or running.
    jobs: i64,
    /// Notifications nobody has read.
    unread: i64,
}

#[derive(Default, serde::Deserialize)]
struct Outcome {
    #[serde(default)]
    error: String,
    #[serde(default)]
    done: String,
    // An address looked up in the CrowdSec bans.
    #[serde(default)]
    q: String,
}

impl Frame {
    async fn new(
        state: &AppState,
        headers: &HeaderMap,
        user: CurrentUser,
        outcome: &Outcome,
    ) -> Self {
        let t = i18n::from_request(headers);
        let admin = user.is_admin();
        let server = if admin {
            system_info(state).await.map(|info| Band { info })
        } else {
            None
        };
        Self {
            t,
            account: user.username.as_str().to_owned(),
            admin,
            csrf: Some(user.csrf),
            error: t.error(&outcome.error),
            done: outcome.done == "1",
            installed: state.installed,
            server,
            jobs: acpalius_core::db::active_jobs(&state.pool)
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "cannot count the jobs");
                    0
                }),
            unread: acpalius_core::db::events::unread(&state.pool)
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "cannot count the notifications");
                    0
                }),
        }
    }
}

// Askama reads fields of the template itself, so each page repeats the frame.
macro_rules! page {
    ($template:literal $name:ident { $($field:ident: $type:ty),* }) => {
        #[derive(askama::Template)]
        #[template(path = $template)]
        // The Account page shares the frame but has no area menu.
        #[allow(dead_code)]
        struct $name {
            t: &'static $crate::i18n::Texts,
            csrf: Option<String>,
            account: String,
            admin: bool,
            error: Option<&'static str>,
            done: bool,
            installed: $crate::installed::Installed,
            server: Option<super::Band>,
            jobs: i64,
            unread: i64,
            section: &'static str,
            $($field: $type),*
        }

        impl $name {
            // One argument per field of the template.
            #[allow(clippy::too_many_arguments)]
            fn of(frame: super::Frame, section: &'static str, $($field: $type),*) -> Self {
                Self {
                    t: frame.t,
                    csrf: frame.csrf,
                    account: frame.account,
                    admin: frame.admin,
                    error: frame.error,
                    done: frame.done,
                    installed: frame.installed,
                    server: frame.server,
                    jobs: frame.jobs,
                    unread: frame.unread,
                    section,
                    $($field),*
                }
            }
        }
    };
}

use page;

async fn ask(state: &AppState, request: DaemonRequest) -> Option<DaemonResponse> {
    ipc_client::request(&state.daemon_socket, request, LOOK_WAIT).await
}

/// What the daemon last applied, kept in `state.db`. Defaults when nothing
/// valid is stored.
async fn stored_settings<T: serde::de::DeserializeOwned + Default>(
    state: &AppState,
    name: &str,
) -> T {
    match acpalius_core::db::config::setting(&state.pool, name).await {
        Ok(Some(value)) => serde_json::from_str(&value).unwrap_or_default(),
        Ok(None) => T::default(),
        Err(error) => {
            tracing::warn!(%error, setting = name, "cannot read stored settings");
            T::default()
        }
    }
}

async fn system_info(state: &AppState) -> Option<SystemInfo> {
    match ask(state, DaemonRequest::SystemInfo).await? {
        DaemonResponse::SystemInfo { info } => Some(info),
        _ => None,
    }
}

/// The `?error=` code of a refusal.
fn error_code(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotFound => "gone",
        ErrorCode::Refused => "refused",
        ErrorCode::Conflict => "taken",
        ErrorCode::ConfigRejected => "certificate",
        ErrorCode::PhpConfigRejected => "php_config",
        ErrorCode::ServiceConfigRejected => "service_config",
        ErrorCode::Rejected => "rejected",
        ErrorCode::Unsupported => "unsupported",
        ErrorCode::BadRequest => "invalid",
        ErrorCode::Internal => "daemon",
    }
}

/// Has the daemon carry out `request`, notes it, and goes back to `page` with
/// how it went.
async fn order(
    state: &AppState,
    user: &CurrentUser,
    page: &str,
    action: &str,
    detail: &str,
    request: DaemonRequest,
) -> Page {
    order_within(state, user, page, action, detail, request, CHANGE_WAIT).await
}

/// `order` for a change that is slower than most.
async fn order_within(
    state: &AppState,
    user: &CurrentUser,
    page: &str,
    action: &str,
    detail: &str,
    request: DaemonRequest,
    wait: std::time::Duration,
) -> Page {
    let reply = ipc_client::request(&state.daemon_socket, request, wait).await;
    // Why it was refused is written down with it, or nobody can tell.
    let mut said = detail.to_owned();
    let failure = match reply {
        Some(
            DaemonResponse::Done | DaemonResponse::Update { .. } | DaemonResponse::Packages { .. },
        ) => None,
        Some(DaemonResponse::Error { code, message }) => {
            said = format!(
                "{detail}: {}",
                message.chars().take(1000).collect::<String>()
            );
            Some(error_code(code))
        }
        _ => Some("daemon"),
    };
    audit::record(
        state,
        user.username.as_str(),
        action,
        &said,
        failure.is_none(),
    )
    .await;
    // `page` may already say which part of it is open.
    let next = if page.contains('?') { '&' } else { '?' };
    match failure {
        None => redirect(&format!("{page}{next}done=1")),
        Some(code) => redirect(&format!("{page}{next}error={code}")),
    }
}
