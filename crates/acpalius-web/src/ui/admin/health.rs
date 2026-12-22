//! Tools → Server health: every check with what to do about it.

use acpalius_core::db::{accounts, config, panel};
use std::time::Duration;

use acpalius_core::hostfix::HostFix;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::health::{Health, WIZARD_SETTING, check};
use crate::ui::{Page, newer_release, redirect, render};

page!("web/admin/health.html" HealthTemplate {
    health: Health,
    score_text: String
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let t = crate::i18n::from_request(&headers);
    let accounts = accounts::list_users(&state.pool).await?;
    let sites = panel::list_sites(&state.pool).await?;
    let me = user.username.as_str().to_owned();
    let machine = match ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::SystemInfo,
        Duration::from_secs(5),
    )
    .await
    {
        Some(DaemonResponse::SystemInfo { info }) => Some(info),
        _ => None,
    };
    let health = check(
        &state.pool,
        t,
        &me,
        &accounts,
        &sites,
        newer_release().is_some(),
        machine.as_ref(),
        crate::ui::health::package_report(&state).await.as_ref(),
    )
    .await?;
    let score_text = format!("{}%", health.score());
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&HealthTemplate::of(frame, "tools", health, score_text))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

/// "Do not show this again": the first-run dialog stays closed.
pub(super) async fn dismiss(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    config::set_setting(&state.pool, WIZARD_SETTING, "dismissed").await?;
    audit::record(
        &state,
        request.user.username.as_str(),
        "health.wizard",
        "dismissed",
        true,
    )
    .await;
    redirect("/")
}

#[derive(Deserialize)]
pub(super) struct FixForm {
    fix: String,
    #[serde(default)]
    mb: String,
}

/// A button of the list: the daemon does it, and says if it could not.
pub(super) async fn fix(State(state): State<AppState>, request: Protected<FixForm>) -> Page {
    let form = &request.form;
    let fix = match form.fix.as_str() {
        "quota" => HostFix::DiskQuota,
        "swap" => match form.mb.trim().parse().ok().map(HostFix::swap) {
            Some(Ok(fix)) => fix,
            _ => return redirect("/admin/health?error=invalid"),
        },
        _ => return redirect("/admin/health?error=invalid"),
    };
    // Installing the quota tools can take a while.
    let wait = Duration::from_secs(900);
    let reply = ipc_client::request(&state.daemon_socket, DaemonRequest::Fix { fix }, wait).await;
    let (ok, error) = match reply {
        Some(DaemonResponse::Done) => (true, ""),
        Some(DaemonResponse::Error { code, .. }) => (
            false,
            match code {
                ErrorCode::Conflict => "fix_exists",
                ErrorCode::NotFound => "fix_fstab",
                ErrorCode::Unsupported => "fix_unsupported",
                _ => "daemon",
            },
        ),
        _ => (false, "daemon"),
    };
    audit::record(
        &state,
        request.user.username.as_str(),
        "health.fix",
        fix.name(),
        ok,
    )
    .await;
    if ok {
        redirect("/admin/health?done=1")
    } else {
        redirect(&format!("/admin/health?error={error}"))
    }
}
