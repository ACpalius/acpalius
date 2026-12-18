//! Admin Area → Instance → Update: what is installed, whether a newer release
//! exists, one button to install it and the log of that run.

use acpalius_core::admin::{UpdateAction, UpdateInfo};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

#[path = "update_progress.rs"]
mod progress;

use progress::{Outcome as RunOutcome, Progress};

use super::{Frame, Outcome, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, render};

pub(super) const PAGE: &str = "/admin/instance/update";
/// Asking for the newest release goes out to GitHub.
const ASK_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

page!("web/admin/update.html" UpdateTemplate {
    info: Option<UpdateInfo>,
    progress: Option<Progress>,
    state_text: &'static str,
    level: &'static str,
    live: bool,
    instance_tab: &'static str
});

#[derive(Deserialize)]
pub(super) struct View {
    #[serde(default)]
    check: String,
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
    let request = DaemonRequest::Update { action };
    // No answer while the update restarts the daemon: the page says so.
    let info = match ipc_client::request(&state.daemon_socket, request, ASK_WAIT).await {
        Some(DaemonResponse::Update { info }) => Some(info),
        _ => None,
    };
    let frame = Frame::new(&state, &headers, user, &outcome).await;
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
    let live = info.as_ref().is_none_or(|info| info.running);
    render(&UpdateTemplate::of(
        frame, "instance", info, run, state_text, level, live, "update",
    ))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn start(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    order(
        &state,
        &request.user,
        PAGE,
        "panel.update",
        "",
        DaemonRequest::Update {
            action: UpdateAction::Start,
        },
    )
    .await
}
