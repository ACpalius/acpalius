//! The settings every site's Redis shares, as typed fields. The daemon
//! writes each site's config.

use acpalius_core::ipc::DaemonRequest;
use acpalius_core::service_settings::{REDIS_SETTING, RedisPolicy, RedisSettings};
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

pub(super) const PAGE: &str = "/admin/instance/settings/redis";

page!("web/admin/services/redis.html" RedisTemplate {
    service: &'static str,
    settings: RedisSettings,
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
    let settings: RedisSettings = stored_settings(&state, REDIS_SETTING).await;
    let present = state.installed.redis;
    let cards = tweaks::cards(Service::Redis, settings.tweaks(), frame.t);
    render(&RedisTemplate::of(
        frame, "instance", "redis", settings, cards, present,
    ))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    policy: String,
    idle_timeout_s: String,
    max_clients: String,
}

fn settings(form: &SettingsForm) -> Option<RedisSettings> {
    let max_clients = form.max_clients.trim();
    RedisSettings::new(
        RedisPolicy::parse(&form.policy).ok()?,
        form.idle_timeout_s.trim().parse().ok()?,
        if max_clients.is_empty() {
            None
        } else {
            Some(max_clients.parse().ok()?)
        },
    )
    .ok()
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Some(settings) = settings(&request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let stored: RedisSettings = stored_settings(&state, REDIS_SETTING).await;
    let settings = settings.with_tweaks(stored.tweaks().clone());
    change(&state, &request.user, "service.redis", settings).await
}

/// The fine settings, on top of the basic ones that are stored.
pub(super) async fn tweaks(
    State(state): State<AppState>,
    request: Protected<HashMap<String, String>>,
) -> Page {
    let Some(tweaks) = tweaks::parse(Service::Redis, &request.form) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let stored: RedisSettings = stored_settings(&state, REDIS_SETTING).await;
    change(
        &state,
        &request.user,
        "service.redis.tweaks",
        stored.with_tweaks(tweaks),
    )
    .await
}

pub(super) async fn tweaks_reset(State(state): State<AppState>, request: Protected<Empty>) -> Page {
    let stored: RedisSettings = stored_settings(&state, REDIS_SETTING).await;
    change(
        &state,
        &request.user,
        "service.redis.tweaks.reset",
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
        "service.redis.reset",
        RedisSettings::default(),
    )
    .await
}

async fn change(
    state: &AppState,
    user: &CurrentUser,
    action: &str,
    settings: RedisSettings,
) -> Page {
    if !state.installed.redis {
        return redirect(&format!("{PAGE}?error=unsupported"));
    }
    order(
        state,
        user,
        PAGE,
        action,
        "redis",
        DaemonRequest::SetRedisSettings { settings },
    )
    .await
}
