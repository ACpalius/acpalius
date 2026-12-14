//! Notes who did what, for the Events page.

use acpalius_core::db::audit;

use crate::state::AppState;

/// A log that cannot be written is reported, but does not stop the action.
pub(crate) async fn record(
    state: &AppState,
    actor: &str,
    action: &str,
    detail: &str,
    success: bool,
) {
    tracing::info!(user = actor, action, detail, success, "audit");
    if let Err(error) = audit::record(&state.pool, actor, action, detail, success).await {
        tracing::error!(%error, "audit entry not written");
    }
}
