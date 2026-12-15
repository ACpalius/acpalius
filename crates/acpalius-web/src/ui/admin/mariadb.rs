//! MariaDB's basic settings, as typed fields. The daemon writes the file.

use acpalius_core::ipc::DaemonRequest;
use acpalius_core::service_settings::{MARIADB_SETTING, MariadbSettings};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, page, stored_settings};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

pub(super) const PAGE: &str = "/admin/instance/settings/mariadb";

page!("web/admin/services/mariadb.html" MariadbTemplate {
    service: &'static str,
    settings: MariadbSettings,
    present: bool
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let settings = stored_settings(&state, MARIADB_SETTING).await;
    let present = state.installed.mariadb;
    render(&MariadbTemplate::of(
        frame, "instance", "mariadb", settings, present,
    ))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    max_connections: String,
    innodb_buffer_pool_mb: String,
    max_allowed_packet_mb: String,
    #[serde(default)]
    slow_query_log: String,
    long_query_time_s: String,
}

/// An empty field keeps the profile's value.
fn optional(text: &str) -> Result<Option<u32>, std::num::ParseIntError> {
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else {
        text.parse().map(Some)
    }
}

fn settings(form: &SettingsForm) -> Option<MariadbSettings> {
    MariadbSettings::new(
        optional(&form.max_connections).ok()?,
        optional(&form.innodb_buffer_pool_mb).ok()?,
        optional(&form.max_allowed_packet_mb).ok()?,
        form.slow_query_log == "on",
        form.long_query_time_s.trim().parse().ok()?,
    )
    .ok()
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Some(settings) = settings(&request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    change(&state, &request.user, "service.mariadb", settings).await
}

#[derive(Deserialize)]
pub(super) struct Empty {}

pub(super) async fn reset(State(state): State<AppState>, request: Protected<Empty>) -> Page {
    change(
        &state,
        &request.user,
        "service.mariadb.reset",
        MariadbSettings::default(),
    )
    .await
}

async fn change(
    state: &AppState,
    user: &CurrentUser,
    action: &str,
    settings: MariadbSettings,
) -> Page {
    if !state.installed.mariadb {
        return redirect(&format!("{PAGE}?error=unsupported"));
    }
    order(
        state,
        user,
        PAGE,
        action,
        "mariadb",
        DaemonRequest::SetMariadbSettings { settings },
    )
    .await
}
