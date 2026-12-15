//! PostgreSQL's basic settings, as typed fields. The daemon writes the
//! drop-in of every cluster.

use acpalius_core::ipc::DaemonRequest;
use acpalius_core::service_settings::{POSTGRESQL_SETTING, PostgresqlSettings};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use std::collections::HashMap;

use acpalius_core::tweaks::{Service, Tweaks};

use super::tweaks::{self, Card};
use super::{Frame, Outcome, order, page, stored_settings};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

pub(super) const PAGE: &str = "/admin/instance/settings/postgresql";

page!("web/admin/services/postgresql.html" PostgresqlTemplate {
    service: &'static str,
    settings: PostgresqlSettings,
    cards: Vec<Card>,
    present: bool
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let settings: PostgresqlSettings = stored_settings(&state, POSTGRESQL_SETTING).await;
    let present = state.installed.postgresql;
    let cards = tweaks::cards(Service::Postgresql, settings.tweaks(), frame.t);
    render(&PostgresqlTemplate::of(
        frame,
        "instance",
        "postgresql",
        settings,
        cards,
        present,
    ))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    max_connections: String,
    shared_buffers_mb: String,
    work_mem_mb: String,
    log_min_duration_ms: String,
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

fn settings(form: &SettingsForm) -> Option<PostgresqlSettings> {
    PostgresqlSettings::new(
        optional(&form.max_connections).ok()?,
        optional(&form.shared_buffers_mb).ok()?,
        optional(&form.work_mem_mb).ok()?,
        optional(&form.log_min_duration_ms).ok()?,
    )
    .ok()
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Some(settings) = settings(&request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let stored: PostgresqlSettings = stored_settings(&state, POSTGRESQL_SETTING).await;
    let settings = settings.with_tweaks(stored.tweaks().clone());
    change(&state, &request.user, "service.postgresql", settings).await
}

/// The fine settings, on top of the basic ones that are stored.
pub(super) async fn tweaks(
    State(state): State<AppState>,
    request: Protected<HashMap<String, String>>,
) -> Page {
    let Some(tweaks) = tweaks::parse(Service::Postgresql, &request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let stored: PostgresqlSettings = stored_settings(&state, POSTGRESQL_SETTING).await;
    change(
        &state,
        &request.user,
        "service.postgresql.tweaks",
        stored.with_tweaks(tweaks),
    )
    .await
}

pub(super) async fn tweaks_reset(State(state): State<AppState>, request: Protected<Empty>) -> Page {
    let stored: PostgresqlSettings = stored_settings(&state, POSTGRESQL_SETTING).await;
    change(
        &state,
        &request.user,
        "service.postgresql.tweaks.reset",
        stored.with_tweaks(Tweaks::default()),
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct Empty {}

pub(super) async fn reset(State(state): State<AppState>, request: Protected<Empty>) -> Page {
    change(
        &state,
        &request.user,
        "service.postgresql.reset",
        PostgresqlSettings::default(),
    )
    .await
}

async fn change(
    state: &AppState,
    user: &CurrentUser,
    action: &str,
    settings: PostgresqlSettings,
) -> Page {
    if !state.installed.postgresql {
        return redirect(&format!("{PAGE}?error=unsupported"));
    }
    order(
        state,
        user,
        PAGE,
        action,
        "postgresql",
        DaemonRequest::SetPostgresqlSettings { settings },
    )
    .await
}
