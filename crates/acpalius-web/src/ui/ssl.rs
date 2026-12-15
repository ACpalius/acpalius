//! The SSL/TLS tab of a site: the certificate it is served with. Only the
//! daemon reads or writes the private key; this side checks the shape of what
//! a person pastes, hands it over, and says how it went.

use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::certificate::{CertProblem, ChainPem, PrivateKeyPem, format_date};
use acpalius_core::db::certificates;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Nothing, Page, PageQuery, find_site, not_found, parse_site_id, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;

use std::time::Duration;

/// Two PEM texts, form encoded, with room for the encoding.
const INSTALL_FORM_BYTES: usize = 160 * 1024;
/// OpenResty is tested and reloaded; that can take a moment.
const CHANGE_WAIT: Duration = Duration::from_secs(60);
const EXPIRING_DAYS: i64 = 14;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/ssl", get(tab))
        .route(
            "/sites/{id}/ssl/install",
            post(install).layer(DefaultBodyLimit::max(INSTALL_FORM_BYTES)),
        )
        .route("/sites/{id}/ssl/remove", post(remove))
        .route("/sites/{id}/ssl/force", post(force))
}

/// What the tab shows of the installed certificate.
pub(super) struct CertView {
    pub issuer: String,
    pub fingerprint: String,
    pub valid_from: String,
    pub valid_until: String,
    pub days_left: i64,
    /// `valid`, `soon` or `expired`.
    pub state: &'static str,
    pub force_https: bool,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

impl CertView {
    fn of(found: certificates::Installed, now: i64) -> Self {
        let days_left = (found.not_after - now).div_euclid(86_400);
        let state = if found.not_after <= now {
            "expired"
        } else if days_left < EXPIRING_DAYS {
            "soon"
        } else {
            "valid"
        };
        Self {
            issuer: found.issuer,
            fingerprint: found.fingerprint,
            valid_from: format_date(found.not_before),
            valid_until: format_date(found.not_after),
            days_left,
            state,
            force_https: found.force_https,
        }
    }
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let found = certificates::installed(&state.pool, site.id).await?;
    let mut page = SiteTemplate::new(&state, user, &headers, site, "ssl", &query.error).await?;
    page.cert = found.map(|found| CertView::of(found, now()));
    render(&page)
}

fn back(id: impl std::fmt::Display) -> String {
    format!("/sites/{id}/ssl")
}

/// Sends `request`, notes how it went, and returns to the tab.
async fn order(
    state: &AppState,
    user: &CurrentUser,
    id: acpalius_core::validation::SiteId,
    action: &str,
    request: DaemonRequest,
) -> Page {
    let reply = ipc_client::request(&state.daemon_socket, request, CHANGE_WAIT).await;
    let failure = match reply {
        Some(DaemonResponse::Done) => None,
        Some(DaemonResponse::Error { code, message }) => Some(match code {
            ErrorCode::Rejected => {
                CertProblem::from_code(&message).map_or("refused", CertProblem::code)
            }
            ErrorCode::ConfigRejected => "ssl_config",
            ErrorCode::NotFound => "gone",
            ErrorCode::Refused => "refused",
            _ => "daemon",
        }),
        _ => Some("daemon"),
    };
    audit::record(
        state,
        user.username.as_str(),
        action,
        &format!("site {id}"),
        failure.is_none(),
    )
    .await;
    match failure {
        None => redirect(&back(id)),
        Some(code) => redirect(&format!("{}?error={code}", back(id))),
    }
}

#[derive(Deserialize)]
struct InstallForm {
    #[serde(default)]
    chain: String,
    #[serde(default)]
    key: String,
}

async fn install(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<InstallForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let parsed = ChainPem::parse(&request.form.chain)
        .and_then(|chain| PrivateKeyPem::parse(&request.form.key).map(|key| (chain, key)));
    let (chain, key) = match parsed {
        Ok(pair) => pair,
        Err(problem) => {
            audit::record(
                &state,
                request.user.username.as_str(),
                "ssl.install",
                &format!("site {id}"),
                false,
            )
            .await;
            return redirect(&format!("{}?error={}", back(id), problem.code()));
        }
    };
    let change = DaemonRequest::InstallCertificate {
        site_id: id,
        chain,
        key,
    };
    order(&state, &request.user, id, "ssl.install", change).await
}

async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let change = DaemonRequest::RemoveCertificate { site_id: id };
    order(&state, &request.user, id, "ssl.remove", change).await
}

#[derive(Deserialize)]
struct ForceForm {
    #[serde(default)]
    enabled: String,
}

async fn force(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<ForceForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let enabled = request.form.enabled == "yes";
    let action = if enabled {
        "ssl.force_https"
    } else {
        "ssl.allow_http"
    };
    let change = DaemonRequest::SetForceHttps {
        site_id: id,
        enabled,
    };
    order(&state, &request.user, id, action, change).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(not_after: i64) -> certificates::Installed {
        certificates::Installed {
            source: "manual".into(),
            issuer: "CN = Test".into(),
            fingerprint: "AA".into(),
            not_before: 0,
            not_after,
            force_https: false,
            installed_at: String::new(),
        }
    }

    #[test]
    fn a_certificate_is_valid_expiring_or_expired() {
        let day = 86_400;
        assert_eq!(CertView::of(found(60 * day), 0).state, "valid");
        assert_eq!(CertView::of(found(5 * day), 0).state, "soon");
        assert_eq!(CertView::of(found(5 * day), 5 * day).state, "expired");
        assert_eq!(CertView::of(found(60 * day), 0).days_left, 60);
    }
}
