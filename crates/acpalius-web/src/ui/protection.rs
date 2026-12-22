//! The Security tab of a site: a password in front of it, and which addresses
//! may reach it.

use acpalius_core::auth::crypt_password;
use std::time::Duration;

use acpalius_core::db::{DbError, access};
use acpalius_core::ipc::DaemonRequest;
use acpalius_core::models::{IpAction, SiteKind};
use acpalius_core::validation::{AuthName, IpNetwork};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Nothing, Page, PageQuery, find_site, not_found, parse_site_id, redirect, render};
use crate::auth::session::{CurrentUser, Protected};
use crate::error::AppError;
use crate::ipc_client;
use crate::state::AppState;

const PASSWORD_BYTES: std::ops::RangeInclusive<usize> = 8..=128;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/security", get(security_tab))
        .route("/sites/{id}/security/auth", post(save_auth))
        .route("/sites/{id}/security/cloudflare", post(save_cloudflare))
        .route("/sites/{id}/security/hardening", post(save_hardening))
        .route("/sites/{id}/security/users", post(add_user))
        .route(
            "/sites/{id}/security/users/{user}/delete",
            post(remove_user),
        )
        .route("/sites/{id}/security/ip", post(add_rule))
        .route("/sites/{id}/security/ip/{rule}/delete", post(remove_rule))
}

async fn security_tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let mut page =
        SiteTemplate::new(&state, user, &headers, site, "security", &query.error).await?;
    page.access = access::access(&state.pool, page.site.id).await?;
    let secured = acpalius_core::db::certificates::installed(&state.pool, page.site.id).await?;
    page.hsts_gap = page.access.hardening.hsts && !secured.is_some_and(|cert| cert.force_https);
    page.scans = Some(super::malware::for_site(&state, &page.site).await?);
    render(&page)
}

/// Back to the tab, with why a change was not made.
fn answer<T>(id: &str, result: Result<T, DbError>) -> Page {
    let tab = format!("/sites/{id}/security");
    match result {
        Ok(_) => redirect(&tab),
        Err(DbError::Conflict) => redirect(&format!("{tab}?error=conflict")),
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}

fn invalid(id: &str) -> Page {
    redirect(&format!("/sites/{id}/security?error=invalid"))
}

#[derive(Deserialize)]
struct AuthForm {
    #[serde(default)]
    enabled: String,
}

async fn save_auth(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<AuthForm>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return not_found();
    };
    let enabled = request.form.enabled == "yes";
    tracing::info!(user = %request.user.username, site_id = %site, enabled, "basic auth changed");
    answer(
        &site.to_string(),
        access::set_basic_auth(&state.pool, site, enabled).await,
    )
}

async fn save_cloudflare(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<AuthForm>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return not_found();
    };
    let enabled = request.form.enabled == "yes";
    tracing::info!(user = %request.user.username, site_id = %site, enabled, "cloudflare only changed");
    answer(
        &site.to_string(),
        access::set_cloudflare_only(&state.pool, site, enabled).await,
    )
}

#[derive(Deserialize)]
struct HardeningForm {
    #[serde(default)]
    security_headers: String,
    #[serde(default)]
    hsts: String,
    #[serde(default)]
    block_xmlrpc: String,
}

async fn save_hardening(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<HardeningForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = request.form;
    let hardening = access::Hardening {
        security_headers: form.security_headers == "yes",
        hsts: form.hsts == "yes",
        // Only the WordPress form has the box; others keep the safe value.
        block_xmlrpc: site.kind != SiteKind::Wordpress || form.block_xmlrpc == "yes",
    };
    tracing::info!(user = %request.user.username, site_id = %site.id, ?hardening, "hardening changed");
    let saved = access::set_hardening(&state.pool, site.id, hardening).await;
    // Browsers ignore HSTS over plain HTTP, so it only helps when HTTP is sent to
    // HTTPS. With a certificate installed, turning HSTS on turns the redirect on too.
    if saved.is_ok() && hardening.hsts {
        let secured = acpalius_core::db::certificates::installed(&state.pool, site.id).await;
        if secured.is_ok_and(|cert| cert.is_some_and(|cert| !cert.force_https)) {
            let change = DaemonRequest::SetForceHttps {
                site_id: site.id,
                enabled: true,
            };
            let _ =
                ipc_client::request(&state.daemon_socket, change, Duration::from_secs(60)).await;
        }
    }
    answer(&site.id.to_string(), saved)
}

#[derive(Deserialize)]
struct UserForm {
    name: String,
    new_password: String,
}

/// Hashed away from the request threads; only so many at once.
async fn crypt(state: &AppState, password: String) -> Result<String, AppError> {
    // Never closed, so acquiring cannot fail.
    let _permit = state.auth.hashing.acquire().await;
    Ok(tokio::task::spawn_blocking(move || crypt_password(&password)).await??)
}

async fn add_user(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<UserForm>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return not_found();
    };
    let id = site.to_string();
    let form = request.form;
    let Ok(name) = AuthName::parse(form.name.trim()) else {
        return invalid(&id);
    };
    if !PASSWORD_BYTES.contains(&form.new_password.len()) {
        return redirect(&format!("/sites/{id}/security?error=short_password"));
    }
    let hash = crypt(&state, form.new_password).await?;
    tracing::info!(user = %request.user.username, site_id = %site, name = name.as_str(), "basic auth user saved");
    answer(
        &id,
        access::put_auth_user(&state.pool, site, &name, &hash).await,
    )
}

async fn remove_user(
    State(state): State<AppState>,
    Path((id, user_id)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return not_found();
    };
    tracing::info!(user = %request.user.username, site_id = %site, "basic auth user removed");
    answer(
        &site.to_string(),
        access::delete_auth_user(&state.pool, site, user_id).await,
    )
}

#[derive(Deserialize)]
struct RuleForm {
    action: String,
    network: String,
}

async fn add_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RuleForm>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return not_found();
    };
    let id = site.to_string();
    let (Ok(action), Ok(network)) = (
        IpAction::parse(&request.form.action),
        IpNetwork::parse(request.form.network.trim()),
    ) else {
        return invalid(&id);
    };
    tracing::info!(user = %request.user.username, site_id = %site, %network, action = action.as_str(), "address rule added");
    answer(
        &id,
        access::add_ip_rule(&state.pool, site, action, network).await,
    )
}

async fn remove_rule(
    State(state): State<AppState>,
    Path((id, rule)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    tracing::info!(user = %request.user.username, site_id = %site.id, "address rule removed");
    answer(
        &site.id.to_string(),
        access::delete_ip_rule(&state.pool, site.id, rule).await,
    )
}
