//! Signing in to an installed WordPress and updating it, from its dashboard.

use std::time::Duration;

use acpalius_core::db::{config, wordpress as store};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::Site;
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

pub(super) fn routes() -> Router<AppState> {
    Router::new()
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
    // Without a certificate the administrator's cookie would cross the network
    // in the clear.
    let tls = config::site_config(&state.pool, site.id).await?.tls;
    if tls.is_none() {
        return redirect(&format!("/sites/{}?error=wordpress_tls", site.id));
    }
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
    render(&Leave {
        t: i18n::from_request(&headers),
        url: format!("https://{}/{file}", site.domain.as_str()),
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
    pub admin_url: String,
    /// The answer to a successful update.
    pub updated: bool,
}

pub(super) async fn card(state: &AppState, site: &Site) -> Result<WpCard, AppError> {
    Ok(WpCard {
        installed: store::installed(&state.pool, site.id).await?,
        updated: false,
        admin_url: format!("http://{}/wp-admin/", site.domain.as_str()),
    })
}
