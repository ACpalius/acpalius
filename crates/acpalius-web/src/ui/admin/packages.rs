//! Admin Area → System updates: the server's packages the panel relies on,
//! what is new for each and a button to install it.

use std::time::Duration;

use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::packages::{Component, PackageAction, PackageReport};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order_within, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, render};

pub(super) const PAGE: &str = "/admin/packages";
/// Longer than the daemon's own limit for asking the repositories.
const WAIT: Duration = Duration::from_secs(250);

page!("web/admin/packages.html" PackagesTemplate {
    report: Option<PackageReport>,
    live: bool
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let request = DaemonRequest::Packages {
        action: PackageAction::Status,
    };
    let report = match ipc_client::request(&state.daemon_socket, request, WAIT).await {
        Some(DaemonResponse::Packages { report }) => Some(report),
        _ => None,
    };
    let live = report.as_ref().is_none_or(|report| report.running);
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&PackagesTemplate::of(frame, "packages", report, live))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

async fn send(state: &AppState, user: &CurrentUser, action: PackageAction, what: &str) -> Page {
    let request = DaemonRequest::Packages { action };
    order_within(state, user, PAGE, "packages.update", what, request, WAIT).await
}

pub(super) async fn refresh(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    send(&state, &request.user, PackageAction::Refresh, "refresh").await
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
        return crate::ui::redirect(&format!("{PAGE}?error=invalid"));
    };
    let action = PackageAction::Upgrade(component);
    send(&state, &request.user, action, component.name()).await
}
