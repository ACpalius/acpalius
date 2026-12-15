//! OpenResty's basic settings, as typed fields. The daemon writes the file.

use acpalius_core::ipc::DaemonRequest;
use acpalius_core::service_settings::{OPENRESTY_SETTING, OpenrestySettings};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, page, stored_settings};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

pub(super) const PAGE: &str = "/admin/instance/settings/openresty";

page!("web/admin/services/openresty.html" OpenrestyTemplate {
    service: &'static str,
    settings: OpenrestySettings
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let settings = stored_settings(&state, OPENRESTY_SETTING).await;
    render(&OpenrestyTemplate::of(
        frame,
        "instance",
        "openresty",
        settings,
    ))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    client_max_body_mb: String,
    #[serde(default)]
    gzip: String,
    keepalive_timeout_s: String,
    worker_connections: String,
}

fn settings(form: &SettingsForm) -> Option<OpenrestySettings> {
    OpenrestySettings::new(
        form.client_max_body_mb.trim().parse().ok()?,
        form.gzip == "on",
        form.keepalive_timeout_s.trim().parse().ok()?,
        form.worker_connections.trim().parse().ok()?,
    )
    .ok()
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Some(settings) = settings(&request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    change(&state, &request.user, "service.openresty", settings).await
}

#[derive(Deserialize)]
pub(super) struct Empty {}

pub(super) async fn reset(State(state): State<AppState>, request: Protected<Empty>) -> Page {
    change(
        &state,
        &request.user,
        "service.openresty.reset",
        OpenrestySettings::default(),
    )
    .await
}

async fn change(
    state: &AppState,
    user: &CurrentUser,
    action: &str,
    settings: OpenrestySettings,
) -> Page {
    order(
        state,
        user,
        PAGE,
        action,
        "openresty",
        DaemonRequest::SetOpenrestySettings { settings },
    )
    .await
}
