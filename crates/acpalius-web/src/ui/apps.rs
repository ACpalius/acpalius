//! An application chosen while a site is added. The site is made first; this
//! waits until it is ready and then asks the daemon to install. The
//! administrator's password is never stored: it only lives in this task.

use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::apps::{App, AppInstall, MIN_PASSWORD};
use acpalius_core::auth::random_token;
use acpalius_core::db::events::Severity;
use acpalius_core::db::{self, apps as app_store, events, wordpress as wp_store};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Site, SiteKind, SiteStatus};
use acpalius_core::validation::SiteId;
use acpalius_core::wordpress::{WpInstall, WpPassword, WpTitle, WpUser};

use super::AppError;
use crate::audit;
use crate::ipc_client;
use crate::state::AppState;

/// Just under what the panel's own web server waits for an answer.
const INSTALL_WAIT: Duration = Duration::from_secs(290);
/// How often and how long a new site is waited for.
const READY_STEP: Duration = Duration::from_secs(3);
const READY_STEPS: u32 = 200;

/// What the new-site form sends about the application.
pub(super) struct Given<'a> {
    pub title: &'a str,
    pub admin_user: &'a str,
    pub admin_email: &'a str,
    pub password: &'a str,
    pub multisite: bool,
}

/// An installation that waits for its site.
pub(super) enum Order {
    Wordpress(WpInstall),
    App(AppInstall),
}

impl Order {
    fn label(&self) -> &'static str {
        match self {
            Self::Wordpress(_) => "WordPress",
            Self::App(order) => order.app.label(),
        }
    }

    /// The order for a form that chose `kind`; `None` when a value is refused.
    /// A framework has no accounts, so what it leaves empty is filled in and
    /// never used.
    pub(super) fn parse(kind: &str, given: &Given<'_>, domain: &str) -> Option<Self> {
        let app = App::parse(kind);
        let has_login = app.is_none_or(App::has_login);
        if has_login && given.password.chars().count() < MIN_PASSWORD {
            return None;
        }
        let email = format!("admin@{domain}");
        let or = |value: &str, fallback: &str| {
            let value = value.trim();
            if !has_login && value.is_empty() {
                fallback.to_owned()
            } else {
                value.to_owned()
            }
        };
        let password = if has_login {
            given.password.to_owned()
        } else {
            random_token().ok()?.chars().take(20).collect()
        };
        let title = or(given.title, app.map_or("WordPress", App::label));
        let title = WpTitle::parse(&title).ok()?;
        let admin_user = WpUser::parse(&or(given.admin_user, "admin")).ok()?;
        let admin_email = EmailAddress::parse(&or(given.admin_email, &email)).ok()?;
        let password = WpPassword::parse(&password).ok()?;
        Some(match app {
            Some(app) => Self::App(AppInstall {
                app,
                title,
                admin_user,
                admin_email,
                password,
            }),
            None => Self::Wordpress(WpInstall {
                title,
                admin_user,
                admin_email,
                password,
                multisite: given.multisite,
            }),
        })
    }
}

/// Installs once the site is ready, and says how it went in the events.
pub(super) fn queue(state: AppState, actor: String, site_id: SiteId, domain: String, order: Order) {
    state.set_installing(site_id, Some(order.label()));
    tokio::spawn(async move {
        let label = order.label();
        let done = install(&state, site_id, order).await;
        let action = if label == "WordPress" {
            "wordpress.install"
        } else {
            "app.install"
        };
        let detail = format!("site {site_id}, {label}");
        audit::record(&state, &actor, action, &detail, done).await;
        let (severity, message) = if done {
            (Severity::Info, format!("{label} is installed on {domain}"))
        } else {
            (
                Severity::Warning,
                format!(
                    "{label} could not be installed on {domain}; delete the site and add it again"
                ),
            )
        };
        if let Err(error) = events::record(&state.pool, severity, "apps", &message, true).await {
            tracing::warn!(%error, "the installation event was not recorded");
        }
        state.set_installing(site_id, None);
    });
}

async fn install(state: &AppState, site_id: SiteId, order: Order) -> bool {
    let mut ready = false;
    for _ in 0..READY_STEPS {
        match db::get_site(&state.pool, site_id).await {
            Ok(site) if site.status == SiteStatus::Active => {
                ready = true;
                break;
            }
            Ok(_) => tokio::time::sleep(READY_STEP).await,
            Err(_) => return false,
        }
    }
    if !ready {
        return false;
    }
    let request = match order {
        Order::Wordpress(install) => DaemonRequest::InstallWordpress { site_id, install },
        Order::App(install) => DaemonRequest::InstallApp { site_id, install },
    };
    let reply = ipc_client::request(&state.daemon_socket, request, INSTALL_WAIT).await;
    matches!(reply, Some(DaemonResponse::Done))
}

/// What the overview of a site says about its application.
pub(super) struct AppNote {
    pub label: &'static str,
    pub installing: bool,
    /// Where an installed application is opened; WordPress has its own card.
    pub open_url: Option<String>,
}

pub(super) async fn note(state: &AppState, site: &Site) -> Result<Option<AppNote>, AppError> {
    if let Some(label) = state.installing(site.id) {
        return Ok(Some(AppNote {
            label,
            installing: true,
            open_url: None,
        }));
    }
    let note = |label, open_url| AppNote {
        label,
        installing: false,
        open_url,
    };
    if site.kind == SiteKind::Wordpress {
        let installed = wp_store::installed(&state.pool, site.id).await?;
        return Ok(installed.then(|| note("WordPress", None)));
    }
    if site.kind != SiteKind::Php {
        return Ok(None);
    }
    let installed = app_store::installed(&state.pool, site.id).await?;
    Ok(installed.map(|app| {
        let page = match app {
            App::Joomla => "administrator/",
            App::Drupal => "user/login",
            _ => "",
        };
        let url = format!("http://{}/{page}", site.domain.as_str());
        note(app.label(), Some(url))
    }))
}
