//! Whether a name leads to this server, as a piece of a page that htmx loads,
//! so that a slow DNS answer holds nothing else up.

use std::net::IpAddr;

use acpalius_core::pointing::Pointing;
use acpalius_core::validation::DomainName;
use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Page, find_site, not_found, render, server_ips};
use crate::auth::session::CurrentUser;
use crate::dnscheck::{self, Checked};
use crate::error::AppError;
use crate::i18n::{self, Texts};
use crate::state::AppState;

#[derive(Template)]
#[template(path = "web/components/pointing.html")]
struct PointingTemplate {
    t: &'static Texts,
    domain: String,
    tone: &'static str,
    label: &'static str,
    help: &'static str,
    addresses: Vec<(IpAddr, bool)>,
    ours: String,
    /// Only the verdict, for the overview of a site.
    compact: bool,
}

async fn ours(state: &AppState) -> Result<Vec<IpAddr>, AppError> {
    let listed = server_ips(state).await?;
    let mut found: Vec<IpAddr> = listed.iter().filter_map(|a| a.parse().ok()).collect();
    // Behind NAT the server only knows its private address. Unless the
    // administrator named the addresses, the public one counts as ours too.
    let named = acpalius_core::db::config::setting(&state.pool, "server_ip")
        .await?
        .is_some_and(|text| !text.trim().is_empty());
    if !named
        && let Some(public) = dnscheck::public_ip().await
        && !found.contains(&public)
    {
        found.push(public);
    }
    Ok(found)
}

/// Looks `domain` up and compares it with this server's addresses.
pub(super) async fn look(state: &AppState, domain: &str) -> Result<Checked, AppError> {
    Ok(dnscheck::check(domain, &ours(state).await?).await)
}

async fn fragment(
    state: &AppState,
    headers: &HeaderMap,
    domain: &DomainName,
    compact: bool,
) -> Page {
    let t = i18n::from_request(headers);
    let ours = ours(state).await?;
    let checked = dnscheck::check(domain.as_str(), &ours).await;
    let (tone, label, help) = match checked.pointing {
        Pointing::Here => ("ok", t.pointing_here, t.pointing_here_help),
        Pointing::Partly => ("warn", t.pointing_partly, t.pointing_partly_help),
        Pointing::Elsewhere => ("danger", t.pointing_elsewhere, t.pointing_elsewhere_help),
        Pointing::Cloudflare => ("info", t.pointing_cloudflare, t.pointing_cloudflare_help),
        Pointing::Missing => ("danger", t.pointing_missing, t.pointing_missing_help),
        Pointing::Unknown => ("warn", t.pointing_unknown, t.pointing_unknown_help),
    };
    render(&PointingTemplate {
        t,
        compact,
        domain: domain.to_string(),
        tone,
        label,
        help,
        addresses: checked.addresses,
        ours: ours
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    })
}

pub(super) async fn site(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    fragment(&state, &headers, &site.domain, true).await
}

#[derive(Deserialize)]
pub(super) struct Name {
    #[serde(default, alias = "hostname")]
    check: String,
}

/// For a name typed on the settings page; under `/admin`, administrators only.
pub(super) async fn typed(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(name): Query<Name>,
) -> Page {
    let Ok(domain) = DomainName::parse(&name.check.trim().to_ascii_lowercase()) else {
        return Ok(axum::response::IntoResponse::into_response(""));
    };
    fragment(&state, &headers, &domain, false).await
}
