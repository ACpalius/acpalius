//! Server health: what the server is doing right now.

use acpalius_core::metrics::MetricRange;
use axum::extract::{Query, State};
use axum::http::HeaderMap;

use super::instance::{Row, rows};
use super::{Frame, Outcome, page};
use crate::auth::session::CurrentUser;
use crate::state::AppState;
use crate::ui::dashboard::{System, system as read_system};
use crate::ui::{Page, render};

page!("web/admin/server.html" ServerTemplate {
    system: Option<System>,
    rows: Option<Vec<Row>>,
    ranges: &'static [MetricRange]
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let t = crate::i18n::from_request(&headers);
    let system = read_system(&state, t).await;
    let rows = rows(&state, t).await?;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&ServerTemplate::of(
        frame,
        "server",
        system,
        rows,
        &MetricRange::ALL,
    ))
}
