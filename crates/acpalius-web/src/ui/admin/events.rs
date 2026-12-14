//! The audit log and the history of background tasks.

use acpalius_core::db::{self, audit, panel};
use acpalius_core::models::{Job, JobPayload, JobStatus};
use axum::extract::{Query, State};
use axum::http::HeaderMap;

use super::{Frame, Outcome, page};
use crate::auth::session::CurrentUser;
use crate::state::AppState;
use crate::ui::{Page, render};

const SHOWN: i64 = 100;

/// A task with the site it was for.
struct Task {
    job: Job,
    failed: bool,
    site: String,
}

page!("web/admin/events.html" EventsTemplate {
    entries: Vec<audit::Entry>,
    tasks: Vec<Task>
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let entries = audit::latest(&state.pool, SHOWN).await?;
    let sites = panel::list_sites(&state.pool).await?;
    let tasks = db::latest_jobs(&state.pool, SHOWN)
        .await?
        .into_iter()
        .map(|job| {
            let id = serde_json::from_str::<JobPayload>(&job.payload_json)
                .ok()
                .map(|payload| payload.site_id);
            let site = match id {
                Some(id) => sites
                    .iter()
                    .find(|site| site.id == id)
                    .map_or_else(|| id.user_name(), |site| site.domain.as_str().to_owned()),
                None => String::new(),
            };
            Task {
                failed: job.status == JobStatus::Failed,
                site,
                job,
            }
        })
        .collect();
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&EventsTemplate::of(frame, "events", entries, tasks))
}
