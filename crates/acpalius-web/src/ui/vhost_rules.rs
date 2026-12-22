//! The vhost tab's ready-made settings and rules about folders and files.
//! Only choices are taken from the person; the daemon writes the vhost lines.

use acpalius_core::auth::crypt_password;
use acpalius_core::db::DbError;
use acpalius_core::db::access;
use acpalius_core::db::config;
use acpalius_core::models::{Framework, Site, SiteKind};
use acpalius_core::validation::AuthName;
use acpalius_core::vhost_rules::{NewRule, RuleKind, VhostOptions};
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;
use serde::Deserialize;

use super::{Nothing, Page, find_site, not_found, redirect};
use crate::auth::session::Protected;
use crate::error::AppError;
use crate::state::AppState;

/// The shortest password a protected folder may have.
const PASSWORD_BYTES: std::ops::RangeInclusive<usize> = 8..=200;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/vhost/options", post(save_options))
        .route("/sites/{id}/vhost/rules", post(add_rule))
        .route("/sites/{id}/vhost/rules/{rule}/delete", post(remove_rule))
}

/// What the cards of the tab show.
pub(super) struct VhostCards {
    pub options: VhostOptions,
    pub security_headers: bool,
    pub hsts: bool,
    pub block_xmlrpc: bool,
    pub rules: Vec<RuleRow>,
    /// Images and styles can be served here (not by a proxy or behind Varnish).
    pub assets_ok: bool,
    /// One password already covers the whole site.
    pub sitewide_auth: bool,
    pub wordpress: bool,
    /// Plain PHP: the switch for real 404 answers is offered.
    pub plain_php: bool,
}

pub(super) struct RuleRow {
    pub id: i64,
    pub kind: &'static str,
    pub path: String,
    pub detail: String,
}

pub(super) async fn cards(state: &AppState, site: &Site) -> Result<VhostCards, AppError> {
    let found = config::site_config(&state.pool, site.id).await?.access;
    let rules = found
        .path_rules
        .iter()
        .map(|rule| RuleRow {
            id: rule.id,
            kind: rule.kind.as_str(),
            path: rule.path.as_str().to_owned(),
            detail: match rule.kind {
                RuleKind::Hide | RuleKind::Deny => String::new(),
                RuleKind::Protect => rule.login().0.to_owned(),
                RuleKind::IpOnly => rule.value.clone(),
                RuleKind::Redirect => {
                    let (code, target) = rule.redirect();
                    format!("{code} → {target}")
                }
            },
        })
        .collect();
    Ok(VhostCards {
        options: found.options,
        security_headers: found.hardening.security_headers,
        hsts: found.hardening.hsts,
        block_xmlrpc: found.hardening.block_xmlrpc,
        rules,
        assets_ok: !matches!(site.kind, SiteKind::Proxy(_)) && !site.varnish_enabled,
        sitewide_auth: found.auth_enabled,
        wordpress: site.kind == SiteKind::Wordpress,
        plain_php: site.kind == SiteKind::Php && site.framework == Framework::Generic,
    })
}

fn back(id: impl std::fmt::Display) -> String {
    format!("/sites/{id}/vhost")
}

fn failed(id: impl std::fmt::Display, code: &str) -> Page {
    redirect(&format!("{}?error={code}#rules", back(id)))
}

fn answer<T>(id: impl std::fmt::Display, result: Result<T, DbError>) -> Page {
    match result {
        Ok(_) => redirect(&format!("{}#rules", back(id))),
        Err(DbError::Conflict) => failed(id, "conflict"),
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
struct OptionsForm {
    #[serde(default)]
    gzip: String,
    #[serde(default)]
    asset_cache: String,
    #[serde(default)]
    hotlink: String,
    #[serde(default)]
    block_bots: String,
    #[serde(default)]
    limit_methods: String,
    #[serde(default)]
    permissions_policy: String,
    #[serde(default)]
    strict_404: String,
    #[serde(default)]
    security_headers: String,
    #[serde(default)]
    hsts: String,
    #[serde(default)]
    block_xmlrpc: String,
}

async fn save_options(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<OptionsForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = &request.form;
    let on = |value: &String| value == "yes";
    let mut options = VhostOptions {
        gzip: on(&form.gzip),
        asset_cache: on(&form.asset_cache),
        hotlink: on(&form.hotlink),
        block_bots: on(&form.block_bots),
        limit_methods: on(&form.limit_methods),
        permissions_policy: on(&form.permissions_policy),
        strict_404: on(&form.strict_404)
            && site.kind == SiteKind::Php
            && site.framework == Framework::Generic,
    };
    // Where nothing can be served from, these are not offered; nothing is kept.
    if matches!(site.kind, SiteKind::Proxy(_)) || site.varnish_enabled {
        options.asset_cache = false;
        options.hotlink = false;
    }
    let mut hardening = config::site_config(&state.pool, site.id)
        .await?
        .access
        .hardening;
    hardening.security_headers = on(&form.security_headers);
    hardening.hsts = on(&form.hsts);
    // Only WordPress shows it; other sites keep what they had.
    if site.kind == SiteKind::Wordpress {
        hardening.block_xmlrpc = on(&form.block_xmlrpc);
    }
    tracing::info!(user = %request.user.username, site_id = %site.id, options = %options.to_text(), "vhost settings saved");
    access::set_hardening(&state.pool, site.id, hardening).await?;
    answer(
        site.id,
        access::set_vhost_options(&state.pool, site.id, options).await,
    )
}

#[derive(Deserialize)]
struct RuleForm {
    kind: String,
    #[serde(default)]
    path: String,
    /// The user name of a protected folder.
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
    /// An address or a network.
    #[serde(default)]
    address: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    target: String,
}

async fn add_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RuleForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = request.form;
    let Ok(kind) = RuleKind::parse(&form.kind) else {
        return failed(site.id, "invalid");
    };
    let value = match kind {
        RuleKind::Hide | RuleKind::Deny => String::new(),
        RuleKind::IpOnly => form.address.trim().to_owned(),
        RuleKind::Redirect => format!("{} {}", form.code.trim(), form.target.trim()),
        RuleKind::Protect => {
            if AuthName::parse(form.user.trim()).is_err() {
                return failed(site.id, "invalid");
            }
            if !PASSWORD_BYTES.contains(&form.password.len()) {
                return failed(site.id, "short_password");
            }
            // Hashed away from the request threads; only so many at once.
            let _permit = state.auth.hashing.acquire().await;
            let password = form.password;
            let hash = tokio::task::spawn_blocking(move || crypt_password(&password)).await??;
            format!("{}:{hash}", form.user.trim())
        }
    };
    let Ok(rule) = NewRule::from_parts(kind, &form.path, &value) else {
        return failed(site.id, "invalid");
    };
    tracing::info!(user = %request.user.username, site_id = %site.id, kind = kind.as_str(), path = rule.path.as_str(), "vhost rule added");
    answer(
        site.id,
        access::add_path_rule(&state.pool, site.id, rule).await,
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
    tracing::info!(user = %request.user.username, site_id = %site.id, "vhost rule removed");
    answer(
        site.id,
        access::delete_path_rule(&state.pool, site.id, rule).await,
    )
}
