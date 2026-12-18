//! Tools → Updates: the panel itself, the services it relies on and the rest
//! of the operating system, each with its own check and button.

use std::time::Duration;

use acpalius_core::admin::{UpdateAction, UpdateInfo};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::packages::{Component, PackageAction, PackageReport};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

#[path = "update_progress.rs"]
mod progress;

use progress::{Outcome as RunOutcome, Progress};

use super::{Frame, Outcome, order_within, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render, set_newer_release};

pub(super) const PAGE: &str = "/admin/updates";
/// Asking for the newest release goes out to GitHub.
const ASK_WAIT: Duration = Duration::from_secs(45);
/// Longer than the daemon's own limit for asking the repositories.
const PACKAGE_WAIT: Duration = Duration::from_secs(250);

page!("web/admin/updates.html" UpdatesTemplate {
    info: Option<UpdateInfo>,
    progress: Option<Progress>,
    state_text: &'static str,
    level: &'static str,
    report: Option<PackageReport>,
    live: bool,
    started: bool
});

#[derive(Deserialize)]
pub(super) struct View {
    #[serde(default)]
    check: String,
    #[serde(default)]
    started: String,
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(view): Query<View>,
    Query(outcome): Query<Outcome>,
) -> Page {
    let action = if view.check == "1" {
        UpdateAction::Check
    } else {
        UpdateAction::Status
    };
    // No answer while the update restarts the daemon: the page says so.
    let request = DaemonRequest::Update { action };
    let info = match ipc_client::request(&state.daemon_socket, request, ASK_WAIT).await {
        Some(DaemonResponse::Update { info }) => Some(info),
        _ => None,
    };
    if let Some(info) = info.as_ref().filter(|info| info.checked) {
        set_newer_release(info.latest.clone());
    }
    let request = DaemonRequest::Packages {
        action: PackageAction::Status,
    };
    let report = match ipc_client::request(&state.daemon_socket, request, PACKAGE_WAIT).await {
        Some(DaemonResponse::Packages { report }) => Some(report),
        _ => None,
    };
    let run = info
        .as_ref()
        .map(|info| progress::read(&info.log, info.running))
        .filter(|run| run.outcome != RunOutcome::Idle);
    let t = crate::i18n::from_request(&headers);
    let (state_text, level) = match run.as_ref().map(|run| run.outcome) {
        Some(RunOutcome::Running) => (t.update_running, "ok"),
        Some(RunOutcome::Done) => (t.update_done, "ok"),
        Some(RunOutcome::UpToDate) => (t.up_to_date, "ok"),
        Some(RunOutcome::RolledBack) => (t.update_rolled_back, "warn"),
        Some(RunOutcome::TimedOut) => (t.update_timed_out, "danger"),
        Some(RunOutcome::Failed) => (t.update_failed, "danger"),
        Some(RunOutcome::Idle) | None => ("", "ok"),
    };
    // Also while nothing answers: the update is restarting the daemon.
    let live = info.as_ref().is_none_or(|info| info.running)
        || report.as_ref().is_some_and(|report| report.running);
    let started = !view.started.is_empty() && !live;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&UpdatesTemplate::of(
        frame, "tools", info, run, state_text, level, report, live, started,
    ))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn panel(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    let order = DaemonRequest::Update {
        action: UpdateAction::Start,
    };
    let started = "/admin/updates?started=1";
    let user = &request.user;
    order_within(&state, user, started, "panel.update", "", order, ASK_WAIT).await
}

async fn packages_order(
    state: &AppState,
    user: &CurrentUser,
    action: PackageAction,
    what: &str,
) -> Page {
    let request = DaemonRequest::Packages { action };
    order_within(
        state,
        user,
        PAGE,
        "packages.update",
        what,
        request,
        PACKAGE_WAIT,
    )
    .await
}

pub(super) async fn refresh(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    packages_order(&state, &request.user, PackageAction::Refresh, "refresh").await
}

#[derive(Deserialize)]
pub(super) struct UpgradeForm {
    component: String,
}

pub(super) async fn upgrade(
    State(state): State<AppState>,
    request: Protected<UpgradeForm>,
) -> Page {
    let Some(component) = Component::parse(&request.form.component) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let action = PackageAction::Upgrade(component);
    packages_order(&state, &request.user, action, component.name()).await
}
