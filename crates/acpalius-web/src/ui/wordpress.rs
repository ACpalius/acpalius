//! Installing WordPress on a WordPress site, from its dashboard. The
//! administrator's password is never stored: it goes to the daemon in the
//! request, and a generated one is shown once on the answer.

use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::auth::random_token;
use acpalius_core::db::{config, wordpress as store};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Site, SiteKind};
use acpalius_core::wordpress::{WpInstall, WpPassword, WpTitle, WpUser};
use askama::Template;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use serde::Deserialize;

use super::site::{SiteTemplate, fill_dashboard};
use super::{AppError, Page, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::Protected;
use crate::i18n::{self, Texts};
use crate::ipc_client;
use crate::state::AppState;

/// Downloading and installing is slower than any other change.
const INSTALL_WAIT: Duration = Duration::from_secs(3 * 60);
const LOGIN_WAIT: Duration = Duration::from_secs(20);
/// A generated password's length.
const GENERATED_LENGTH: usize = 20;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/wordpress", post(install))
        .route("/sites/{id}/wordpress/login", post(login))
        .route("/sites/{id}/wordpress/update", post(update))
}

#[derive(Deserialize)]
struct Nothing {}

/// A page that leaves for the site at once. It cannot be a redirect: the
/// panel's `form-action` rule does not let a form lead to another origin.
#[derive(Template)]
#[template(path = "web/wordpress_leave.html")]
struct Leave {
    t: &'static Texts,
    url: String,
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let order = DaemonRequest::WordpressLogin { site_id: site.id };
    let reply = ipc_client::request(&state.daemon_socket, order, LOGIN_WAIT).await;
    let file = match reply {
        // Only the name the daemon makes may end up in the address.
        Some(DaemonResponse::WordpressLogin { file })
            if file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b)) =>
        {
            Some(file)
        }
        _ => None,
    };
    audit::record(
        &state,
        request.user.username.as_str(),
        "wordpress.login",
        &format!("site {}", site.id),
        file.is_some(),
    )
    .await;
    let Some(file) = file else {
        return redirect(&format!("/sites/{}?error=wordpress", site.id));
    };
    let tls = config::site_config(&state.pool, site.id).await?.tls;
    let scheme = if tls.is_some() { "https" } else { "http" };
    render(&Leave {
        t: i18n::from_request(&headers),
        url: format!("{scheme}://{}/{file}", site.domain.as_str()),
    })
}

async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let user = request.user;
    let order = DaemonRequest::WordpressUpdate { site_id: site.id };
    let reply = ipc_client::request(&state.daemon_socket, order, INSTALL_WAIT).await;
    let done = matches!(reply, Some(DaemonResponse::Done));
    let detail = format!("site {}", site.id);
    audit::record(
        &state,
        user.username.as_str(),
        "wordpress.update",
        &detail,
        done,
    )
    .await;
    if !done {
        return redirect(&format!("/sites/{}?error=wordpress", site.id));
    }
    let mut page = SiteTemplate::new(&state, user, &headers, site, "dashboard", "").await?;
    fill_dashboard(&state, &mut page).await?;
    if let Some(wp) = page.wp.as_mut() {
        wp.updated = true;
    }
    render(&page)
}

/// What the WordPress card of the dashboard shows.
pub(super) struct WpCard {
    pub installed: bool,
    /// The generated password, on the one response that installed it.
    pub password: Option<String>,
    pub admin_url: String,
    /// The answer to a successful update.
    pub updated: bool,
}

pub(super) async fn card(state: &AppState, site: &Site) -> Result<WpCard, AppError> {
    Ok(WpCard {
        installed: store::installed(&state.pool, site.id).await?,
        password: None,
        updated: false,
        admin_url: format!("http://{}/wp-admin/", site.domain.as_str()),
    })
}

#[derive(Deserialize)]
struct InstallForm {
    title: String,
    admin_user: String,
    admin_email: String,
    #[serde(default)]
    password: String,
    /// A checkbox: present when ticked.
    #[serde(default)]
    multisite: String,
}

fn parse(form: &InstallForm, password: &str) -> Option<WpInstall> {
    Some(WpInstall {
        title: WpTitle::parse(&form.title).ok()?,
        admin_user: WpUser::parse(form.admin_user.trim()).ok()?,
        admin_email: EmailAddress::parse(form.admin_email.trim()).ok()?,
        password: WpPassword::parse(password).ok()?,
        multisite: !form.multisite.is_empty(),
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
    if site.kind != SiteKind::Wordpress {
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
    let Some(install) = parse(&form, &password) else {
        return back("invalid");
    };
    let order = DaemonRequest::InstallWordpress {
        site_id: site.id,
        install,
    };
    let reply = ipc_client::request(&state.daemon_socket, order, INSTALL_WAIT).await;
    let done = matches!(reply, Some(DaemonResponse::Done));
    let detail = format!("site {}", site.id);
    audit::record(
        &state,
        user.username.as_str(),
        "wordpress.install",
        &detail,
        done,
    )
    .await;
    if !done {
        return back("wordpress");
    }
    let mut page = SiteTemplate::new(&state, user, &headers, site, "dashboard", "").await?;
    fill_dashboard(&state, &mut page).await?;
    if generated && let Some(wp) = page.wp.as_mut() {
        wp.password = Some(password);
        // The page shows a password once: it must not reload itself.
        page.keep_task();
    }
    render(&page)
}
