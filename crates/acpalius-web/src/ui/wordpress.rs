//! Installing WordPress on a WordPress site, from its dashboard. The
//! administrator's password is never stored: it goes to the daemon in the
//! request, and a generated one is shown once on the answer.

use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::auth::random_token;
use acpalius_core::db::wordpress as store;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Site, SiteKind};
use acpalius_core::wordpress::{WpInstall, WpPassword, WpTitle, WpUser};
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

/// Downloading and installing is slower than any other change.
const INSTALL_WAIT: Duration = Duration::from_secs(3 * 60);
/// A generated password's length.
const GENERATED_LENGTH: usize = 20;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/sites/{id}/wordpress", post(install))
}

/// What the WordPress card of the dashboard shows.
pub(super) struct WpCard {
    pub installed: bool,
    /// The generated password, on the one response that installed it.
    pub password: Option<String>,
    pub admin_url: String,
}

pub(super) async fn card(state: &AppState, site: &Site) -> Result<WpCard, AppError> {
    Ok(WpCard {
        installed: store::installed(&state.pool, site.id).await?,
        password: None,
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
