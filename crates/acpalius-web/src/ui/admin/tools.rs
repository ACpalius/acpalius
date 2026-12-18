//! The Tools page: moving a server in, updates and backups.

use axum::extract::{Query, State};
use axum::http::HeaderMap;

use super::{Frame, Outcome, page};
use crate::auth::session::CurrentUser;
use crate::state::AppState;
use crate::ui::{Page, render};

page!("web/admin/tools.html" ToolsTemplate {});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&ToolsTemplate::of(frame, "tools"))
}
