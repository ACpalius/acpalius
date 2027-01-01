//! The server at a glance, to read only. The page carries what rarely changes;
//! the charts ask for their numbers as JSON.

use std::time::Duration;

use acpalius_core::db::accounts::{self, Account};
use acpalius_core::db::panel;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::metrics::{MetricRange, SystemInfo};
use acpalius_core::models::{Framework, PhpVersion, Role};
use askama::Template;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::health::{Health, WIZARD_SETTING, check};
use super::{Page, Totals, redirect, render};
use crate::auth::session::CurrentUser;
use crate::i18n::{self, Texts};
use crate::ipc_client;
use crate::state::AppState;

const WAIT: Duration = Duration::from_secs(5);

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(dashboard))
        .route("/dashboard/metrics", get(metrics))
}

/// The summary card, with sizes already in words.
pub(super) struct System {
    pub info: SystemInfo,
    pub uptime: String,
    pub ram: String,
    pub swap: String,
    pub disk: String,
}

pub(super) async fn system(state: &AppState, t: &Texts) -> Option<System> {
    match ipc_client::request(&state.daemon_socket, DaemonRequest::SystemInfo, WAIT).await {
        Some(DaemonResponse::SystemInfo { info }) => Some(System {
            uptime: uptime(t, info.uptime_secs),
            ram: size(info.ram_mb),
            swap: size(info.swap_mb),
            disk: format!("{} / {}", size(info.disk_used_mb), size(info.disk_total_mb)),
            info,
        }),
        _ => None,
    }
}

/// `1536` MB as `1.5 GB`.
pub(super) fn size(mb: u64) -> String {
    if mb < 1024 {
        format!("{mb} MB")
    } else {
        let tenths = (mb * 10 + 512) / 1024;
        format!("{}.{} GB", tenths / 10, tenths % 10)
    }
}

pub(super) fn uptime(t: &Texts, seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    let (d, h, m) = (t.unit_day, t.unit_hour, t.unit_minute);
    if days > 0 {
        format!("{days} {d} {hours} {h}")
    } else {
        format!("{hours} {h} {minutes} {m}")
    }
}

#[derive(Template)]
#[template(path = "web/dashboard.html")]
struct DashboardTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    system: Option<System>,
    totals: Option<Totals>,
    health: Health,
    /// The first-run dialog, until it is closed for good.
    wizard: bool,
    ranges: &'static [MetricRange],
    /// For the "Add new" dialog, which creates a site or a user.
    managers: Vec<Account>,
    profiles: Vec<super::ProfileChoice>,
    frameworks: &'static [Framework],
    versions: Vec<PhpVersion>,
}

async fn dashboard(user: CurrentUser, State(state): State<AppState>, headers: HeaderMap) -> Page {
    // The server as a whole is the administrator's business.
    if !user.is_admin() {
        return redirect("/sites");
    }
    let t = i18n::from_request(&headers);
    let system = system(&state, t).await;
    let accounts = accounts::list_users(&state.pool).await?;
    let sites = panel::list_sites(&state.pool).await?;
    let totals = Some(Totals::of(&sites, Some(accounts.len())));
    let me = user.username.as_str();
    let newer = super::newer_release().is_some();
    let machine = system.as_ref().map(|system| &system.info);
    let packages = super::health::package_report(&state).await;
    let health = check(
        &state.pool,
        t,
        me,
        &accounts,
        &sites,
        newer,
        machine,
        packages.as_ref(),
    )
    .await?;
    let dismissed = acpalius_core::db::config::setting(&state.pool, WIZARD_SETTING)
        .await?
        .is_some();
    let wizard = !dismissed && health.open().next().is_some();
    let managers = accounts
        .into_iter()
        .filter(|account| account.role == Role::SiteManager)
        .collect();
    render(&DashboardTemplate {
        t,
        account: user.username.as_str().to_owned(),
        admin: true,
        csrf: Some(user.csrf),
        system,
        totals,
        health,
        wizard,
        ranges: &MetricRange::ALL,
        managers,
        profiles: super::profile_choices(&state.pool).await?,
        frameworks: Framework::ALL,
        versions: state.php_versions().await,
    })
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "error": "unavailable" })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct RangeQuery {
    #[serde(default)]
    range: String,
}

async fn metrics(
    _: CurrentUser,
    State(state): State<AppState>,
    Query(query): Query<RangeQuery>,
) -> Response {
    let range = MetricRange::parse(&query.range).unwrap_or(MetricRange::Hour);
    let request = DaemonRequest::Metrics { range };
    match ipc_client::request(&state.daemon_socket, request, WAIT).await {
        Some(DaemonResponse::Metrics { metrics }) => Json(metrics).into_response(),
        _ => unavailable(),
    }
}
