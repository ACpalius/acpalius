//! `acpalius-web`: the unprivileged panel and REST API. It changes `state.db`
//! and asks nothing of the system itself; the daemon does that.

pub mod api;
pub mod assets;
mod audit;
pub mod auth;
pub mod config;
mod error;
pub mod forms;
pub mod i18n;
pub mod installed;
pub mod ipc_client;
pub mod peer;
pub mod security;
mod services;
pub mod state;
pub mod ui;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::get;

use crate::state::AppState;

const MAX_BODY_BYTES: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(ui::routes())
        .nest("/api/v1", api::routes())
        .route("/assets/fonts/{file}", get(assets::font))
        .route("/assets/{file}", get(assets::serve))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::guard,
        ))
        .with_state(state)
}
