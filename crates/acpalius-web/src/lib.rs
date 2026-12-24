//! `acpalius-web`: the unprivileged panel and REST API. It changes `state.db`
//! and asks nothing of the system itself; the daemon does that.

pub mod api;
pub mod assets;
mod audit;
pub mod auth;
pub mod config;
#[cfg(feature = "demo")]
mod demo;
mod dnscheck;
mod error;
pub mod forms;
pub mod i18n;
pub mod installed;
pub mod ipc_client;
pub mod peer;
pub mod security;
pub mod serve;
mod services;
pub mod state;
pub mod tls;
pub mod ui;
pub use ui::watch_releases;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::get;

use crate::state::AppState;

const MAX_BODY_BYTES: usize = 64 * 1024;

pub fn router(state: AppState) -> Router {
    let router = Router::new()
        .merge(ui::routes())
        .nest("/api/v1", api::routes())
        .route("/assets/fonts/{file}", get(assets::font))
        .route("/assets/{file}", get(assets::serve))
        .fallback(ui::fallback)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES));
    #[cfg(feature = "demo")]
    let router = router.layer(middleware::from_fn(demo::read_only));
    router
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::guard,
        ))
        .with_state(state)
}
