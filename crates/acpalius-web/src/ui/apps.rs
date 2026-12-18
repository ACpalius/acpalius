//! The application store on a PHP site's dashboard. The administrator's
//! password is never stored: it goes to the daemon in the request, and a
//! generated one is shown once on the answer.

use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::apps::{App, AppInstall, MIN_PASSWORD};
use acpalius_core::auth::random_token;
use acpalius_core::db::apps as store;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Site, SiteKind};
use acpalius_core::wordpress::{WpPassword, WpTitle, WpUser};
use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use serde::Deserialize;

use super::site::{SiteTemplate, fill_dashboard};
use super::{AppError, Page, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::Protected;
use crate::ipc_client;
use crate::state::AppState;

/// Just under what the panel's own web server waits for an answer.
const INSTALL_WAIT: Duration = Duration::from_secs(290);
/// A generated password's length.
const GENERATED_LENGTH: usize = 20;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/sites/{id}/apps", post(install))
}

/// What the application card of the dashboard shows.
pub(super) struct AppCard {
    pub choices: &'static [App],
    pub installed: Option<App>,
    /// The administrator and the generated password, on the one response that
    /// installed them.
    pub login: Option<String>,
    pub password: Option<String>,
    pub open_url: String,
}

/// The card, for a PHP site whose PHP is new enough.
pub(super) async fn card(state: &AppState, site: &Site) -> Result<Option<AppCard>, AppError> {
    if site.kind != SiteKind::Php {
        return Ok(None);
    }
    let installed = store::installed(&state.pool, site.id).await?;
    if installed.is_none() && !App::runs_on(site.php_version) {
        return Ok(None);
    }
    let page = match installed {
        Some(App::Joomla) => "administrator/",
        Some(App::Drupal) => "user/login",
        _ => "",
    };
    Ok(Some(AppCard {
        choices: &App::ALL,
        installed,
        login: None,
        password: None,
        open_url: format!("http://{}/{page}", site.domain.as_str()),
    }))
}

#[derive(Deserialize)]
struct InstallForm {
    app: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    admin_user: String,
    #[serde(default)]
    admin_email: String,
    #[serde(default)]
    password: String,
}

/// The request for the daemon. A framework has no accounts, so what the form
/// leaves empty for one is filled in and never used.
fn parse(app: App, form: &InstallForm, password: &str, site: &Site) -> Option<AppInstall> {
    let or = |given: &str, fallback: &str| {
        let given = given.trim();
        if !app.has_login() && given.is_empty() {
            fallback.to_owned()
        } else {
            given.to_owned()
        }
    };
    if app.has_login() && password.chars().count() < MIN_PASSWORD {
        return None;
    }
    let email = format!("admin@{}", site.domain.as_str());
    Some(AppInstall {
        app,
        title: WpTitle::parse(&or(&form.title, app.label())).ok()?,
        admin_user: WpUser::parse(&or(&form.admin_user, "admin")).ok()?,
        admin_email: EmailAddress::parse(&or(&form.admin_email, &email)).ok()?,
        password: WpPassword::parse(password).ok()?,
    })
}

async fn install(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<InstallForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let (user, form) = (request.user, request.form);
    let back = |code: &str| redirect(&format!("/sites/{}?error={code}", site.id));
    let Some(app) = App::parse(&form.app) else {
        return back("invalid");
    };
    if site.kind != SiteKind::Php {
        return back("invalid");
    }
    let generated = form.password.is_empty();
    let password = if generated {
        let mut token = random_token()?;
        token.truncate(GENERATED_LENGTH);
        token
    } else {
        form.password.clone()
    };
    let Some(order) = parse(app, &form, &password, &site) else {
        return back("invalid");
    };
    let login = order.admin_user.as_str().to_owned();
    let order = DaemonRequest::InstallApp {
        site_id: site.id,
        install: order,
    };
    let reply = ipc_client::request(&state.daemon_socket, order, INSTALL_WAIT).await;
    let done = matches!(reply, Some(DaemonResponse::Done));
    let detail = format!("site {}, {}", site.id, app.name());
    audit::record(&state, user.username.as_str(), "app.install", &detail, done).await;
    if !done {
        return back("app");
    }
    // Read again: the installation changed the site's web root and vhost.
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let mut page = SiteTemplate::new(&state, user, &headers, site, "dashboard", "").await?;
    fill_dashboard(&state, &mut page).await?;
    if app.has_login()
        && let Some(card) = page.apps.as_mut()
    {
        card.login = Some(login);
        if generated {
            card.password = Some(password);
            // The page shows a password once: it must not reload itself.
            page.keep_task();
        }
    }
    render(&page)
}
