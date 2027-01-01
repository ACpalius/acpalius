//! The SSL/TLS tab of a site: the certificate it is served with. Only the
//! daemon reads or writes the private key; this side checks the shape of what
//! a person pastes, hands it over, and says how it went.

use std::time::{SystemTime, UNIX_EPOCH};

use acpalius_core::acme::{
    ACME_STAGING_SETTING, AcmeMethod, AcmePlan, AcmeProblem, AcmeProgress, AcmeStage,
};
use acpalius_core::certificate::{CertProblem, ChainPem, PrivateKeyPem, format_date};
use acpalius_core::cfssl::{CfSslState, ChosenMode, OriginValidity};
use acpalius_core::db::certificates;
use acpalius_core::db::cloudflare;
use acpalius_core::db::{accounts, acme as renewals, config};
use acpalius_core::dns::DnsProblem;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::pointing::Pointing;
use askama::Template;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Nothing, Page, PageQuery, find_site, not_found, parse_site_id, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n::{self, Texts};
use crate::ipc_client;
use crate::state::AppState;

use std::time::Duration;

/// Two PEM texts, form encoded, with room for the encoding.
const INSTALL_FORM_BYTES: usize = 160 * 1024;
/// OpenResty is tested and reloaded; that can take a moment.
const CHANGE_WAIT: Duration = Duration::from_secs(60);
/// Cloudflare is asked three things in a row.
const CF_WAIT: Duration = Duration::from_secs(40);
/// Let's Encrypt is polled while it checks the domain.
const LE_WAIT: Duration = Duration::from_secs(240);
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
        .route("/sites/{id}/ssl/cf-mode", post(cf_mode))
        .route("/sites/{id}/ssl/origin", post(origin))
        .route("/sites/{id}/ssl/letsencrypt", post(letsencrypt))
        .route("/sites/{id}/ssl/progress", get(progress))
}

/// What the Let's Encrypt card shows.
pub(super) struct LeView {
    /// The person has an address Let's Encrypt can write to.
    pub has_email: bool,
    /// The test servers are in use, whose certificates no browser trusts.
    pub staging: bool,
    /// The person has connected a Cloudflare account (DNS proof, wildcards).
    pub cloudflare: bool,
    pub renewal: Option<RenewalView>,
    /// An order is being worked on right now.
    pub running: bool,
}

pub(super) struct RenewalView {
    pub dns: bool,
    pub names: Vec<String>,
    /// Empty when it has not been tried yet.
    pub last_attempt: String,
    /// A problem code, empty when the last try worked.
    pub last_error: String,
}

/// What the Cloudflare card shows.
pub(super) struct CfView {
    /// `ok`, `none` (no account connected) or the code of what went wrong.
    pub state: &'static str,
    pub mode: &'static str,
    pub proxied: bool,
}

/// What the tab shows of the installed certificate.
pub(super) struct CertView {
    /// `manual` or `cloudflare_origin`.
    pub source: String,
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
            source: found.source,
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
    let cf = cloudflare_view(&state, user.id, site.id).await?;
    let le = lets_encrypt_view(&state, user.id, &site).await?;
    let mut page = SiteTemplate::new(&state, user, &headers, site, "ssl", &query.error).await?;
    page.cert = found.map(|found| CertView::of(found, now()));
    page.cf = Some(cf);
    page.le = Some(le);
    render(&page)
}

async fn lets_encrypt_view(
    state: &AppState,
    user_id: i64,
    site: &acpalius_core::models::Site,
) -> Result<LeView, crate::error::AppError> {
    let renewal = renewals::renewal_of(&state.pool, site.id)
        .await?
        .map(|found| RenewalView {
            dns: found.plan.method == AcmeMethod::Dns,
            names: found.plan.names(site.domain.as_str()),
            last_attempt: if found.last_attempt > 0 {
                format_date(found.last_attempt)
            } else {
                String::new()
            },
            last_error: found.last_error,
        });
    Ok(LeView {
        has_email: accounts::email(&state.pool, user_id).await?.is_some(),
        staging: config::setting(&state.pool, ACME_STAGING_SETTING)
            .await?
            .is_some_and(|value| value == "1"),
        cloudflare: cloudflare::account(&state.pool, user_id).await?.is_some(),
        renewal,
        running: matches!(
            progress_of(state, site.id).await,
            Some(AcmeProgress { running: true, .. })
        ),
    })
}

/// Cloudflare is only asked when the person has connected an account.
async fn cloudflare_view(
    state: &AppState,
    user_id: i64,
    site_id: acpalius_core::validation::SiteId,
) -> Result<CfView, crate::error::AppError> {
    let none = CfView {
        state: "none",
        mode: "",
        proxied: false,
    };
    if cloudflare::account(&state.pool, user_id).await?.is_none() {
        return Ok(none);
    }
    let request = DaemonRequest::CfSslGet { user_id, site_id };
    Ok(
        match ipc_client::request(&state.daemon_socket, request, CF_WAIT).await {
            Some(DaemonResponse::CfSsl {
                state: CfSslState { mode, proxied },
            }) => CfView {
                state: "ok",
                mode: mode.as_str(),
                proxied,
            },
            Some(DaemonResponse::Error {
                code: ErrorCode::Rejected,
                message,
            }) => CfView {
                state: DnsProblem::from_code(&message).map_or("dns_api", DnsProblem::code),
                ..none
            },
            _ => CfView {
                state: "daemon",
                ..none
            },
        },
    )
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
    order_within(state, user, id, action, request, CHANGE_WAIT).await
}

async fn order_within(
    state: &AppState,
    user: &CurrentUser,
    id: acpalius_core::validation::SiteId,
    action: &str,
    request: DaemonRequest,
    wait: Duration,
) -> Page {
    let reply = ipc_client::request(&state.daemon_socket, request, wait).await;
    let failure = match reply {
        Some(DaemonResponse::Done) => None,
        Some(DaemonResponse::Error { code, message }) => Some(match code {
            ErrorCode::Rejected => CertProblem::from_code(&message)
                .map(CertProblem::code)
                .or_else(|| DnsProblem::from_code(&message).map(DnsProblem::code))
                .or_else(|| AcmeProblem::from_code(&message).map(AcmeProblem::code))
                .unwrap_or("refused"),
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
struct ModeForm {
    mode: String,
}

async fn cf_mode(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<ModeForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let Some(mode) = ChosenMode::parse(&request.form.mode) else {
        return redirect(&format!("{}?error=invalid", back(id)));
    };
    let action = format!("cloudflare.ssl_mode.{}", mode.as_str());
    let change = DaemonRequest::CfSslSet {
        user_id: request.user.id,
        site_id: id,
        mode,
    };
    order(&state, &request.user, id, &action, change).await
}

#[derive(Deserialize)]
struct OriginForm {
    validity: String,
}

async fn origin(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<OriginForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let Some(validity) = OriginValidity::parse(&request.form.validity) else {
        return redirect(&format!("{}?error=invalid", back(id)));
    };
    let change = DaemonRequest::IssueOriginCertificate {
        user_id: request.user.id,
        site_id: id,
        validity,
    };
    order(&state, &request.user, id, "cloudflare.origin_cert", change).await
}

#[derive(Deserialize)]
struct LetsEncryptForm {
    #[serde(default)]
    method: String,
    #[serde(default)]
    www: String,
    #[serde(default)]
    wildcard: String,
}

async fn progress_of(
    state: &AppState,
    id: acpalius_core::validation::SiteId,
) -> Option<AcmeProgress> {
    match ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::LetsEncryptProgress { site_id: id },
        CF_WAIT,
    )
    .await
    {
        Some(DaemonResponse::LetsEncryptProgress { progress }) => progress,
        _ => None,
    }
}

async fn letsencrypt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<LetsEncryptForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let form = &request.form;
    let Some(mut method) = AcmeMethod::parse(&form.method) else {
        return redirect(&format!("{}?error=invalid", back(id)));
    };
    // Behind Cloudflare's proxy the file on port 80 often does not come back
    // as it was put out; a DNS record does not depend on the path.
    if method == AcmeMethod::Http
        && cloudflare::account(&state.pool, request.user.id)
            .await?
            .is_some()
        && cloudflare_view(&state, request.user.id, id).await?.proxied
    {
        method = AcmeMethod::Dns;
    }
    let Some(plan) = AcmePlan::new(method, form.www == "yes", form.wildcard == "yes") else {
        return redirect(&format!(
            "{}?error={}",
            back(id),
            AcmeProblem::Method.code()
        ));
    };
    if matches!(
        progress_of(&state, id).await,
        Some(AcmeProgress { running: true, .. })
    ) {
        return redirect(&format!("{}#letsencrypt", back(id)));
    }
    let change = DaemonRequest::IssueLetsEncrypt {
        user_id: request.user.id,
        site_id: id,
        plan,
    };
    // The order takes a while: it runs on its own, and the page follows it.
    let background = state.clone();
    let name = request.user.username.as_str().to_owned();
    tokio::spawn(async move {
        let reply = ipc_client::request(&background.daemon_socket, change, LE_WAIT).await;
        let worked = !matches!(reply, None | Some(DaemonResponse::Error { .. }));
        audit::record(
            &background,
            &name,
            "ssl.letsencrypt",
            &format!("site {id}"),
            worked,
        )
        .await;
    });
    // Long enough for the daemon to have noted the start.
    tokio::time::sleep(Duration::from_millis(250)).await;
    redirect(&format!("{}#letsencrypt", back(id)))
}

#[derive(Template)]
#[template(path = "web/site/ssl_progress.html")]
struct ProgressTemplate {
    t: &'static Texts,
    site_id: String,
    /// `running`, `failed` or `ok`.
    state: &'static str,
    percent: u8,
    stage: &'static str,
    error: &'static str,
    /// Let's Encrypt's own words about a failed proof.
    detail: String,
    next: u32,
}

#[derive(Deserialize)]
struct ProgressQuery {
    #[serde(default)]
    n: u32,
}

/// The bar of the order that runs; asks again every second until it is over.
async fn progress(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<ProgressQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let t = i18n::from_request(&headers);
    let known = progress_of(&state, site.id).await;
    let detail = known.as_ref().map(|k| k.detail.clone()).unwrap_or_default();
    let (view_state, percent, stage, code) = match known {
        Some(AcmeProgress {
            running: true,
            stage,
            ..
        }) => ("running", stage.percent(), stage, String::new()),
        Some(AcmeProgress { error, stage, .. }) if !error.is_empty() => {
            ("failed", stage.percent(), stage, error)
        }
        Some(_) => ("ok", 100, AcmeStage::Done, String::new()),
        // The daemon may not have heard of the order yet.
        None if query.n < 12 => ("running", 2, AcmeStage::Preparing, String::new()),
        None => ("failed", 0, AcmeStage::Preparing, "daemon".into()),
    };
    let code = if code == "acme_challenge"
        && super::pointing::look(&state, site.domain.as_str())
            .await?
            .pointing
            == Pointing::Cloudflare
    {
        "acme_challenge_proxy".to_owned()
    } else {
        code
    };
    let mut response = render(&ProgressTemplate {
        t,
        site_id: site.id.to_string(),
        state: view_state,
        percent,
        stage: t.le_stage(stage.code()),
        error: t.error(&code).unwrap_or(t.error_daemon),
        detail,
        next: query.n + 1,
    })?;
    if view_state == "ok" {
        // The certificate card changes once the order is over.
        response
            .headers_mut()
            .insert("hx-refresh", HeaderValue::from_static("true"));
    }
    Ok(response)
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
