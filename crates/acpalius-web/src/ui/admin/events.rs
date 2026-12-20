//! The audit log and the history of background tasks.

use acpalius_core::db::{self, audit, events, panel};
use acpalius_core::models::{Job, JobPayload, JobStatus};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;

use super::{Frame, Outcome, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

const SHOWN: i64 = 100;

/// A task with the site it was for.
struct Task {
    job: Job,
    failed: bool,
    site: String,
}

/// Which list is open and which line of it is looked at.
#[derive(serde::Deserialize, Default)]
pub(super) struct Pick {
    #[serde(default)]
    tab: String,
    #[serde(default)]
    id: i64,
}

/// One line, in full: what it was, how it ended and why.
struct Detail {
    at: String,
    who: String,
    title: String,
    badge: &'static str,
    status: String,
    body: String,
}

page!("web/admin/events.html" EventsTemplate {
    tab: &'static str,
    selected: i64,
    detail: Option<Detail>,
    happened: Vec<events::Event>,
    entries: Vec<audit::Entry>,
    tasks: Vec<Task>
});

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
    Query(pick): Query<Pick>,
) -> Page {
    let happened = events::latest(&state.pool, SHOWN).await?;
    let entries = audit::latest(&state.pool, SHOWN).await?;
    let sites = panel::list_sites(&state.pool).await?;
    let tasks: Vec<Task> = db::latest_jobs(&state.pool, SHOWN)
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
                    .map_or_else(|| id.file_stem(), |site| site.domain.as_str().to_owned()),
                None => String::new(),
            };
            Task {
                failed: job.status == JobStatus::Failed,
                site,
                job,
            }
        })
        .collect();
    let tab = match pick.tab.as_str() {
        "audit" => "audit",
        "jobs" => "jobs",
        _ => "system",
    };
    let t = crate::i18n::from_request(&headers);
    let detail = match tab {
        "audit" => entries
            .iter()
            .find(|entry| entry.id == pick.id)
            .map(|entry| Detail {
                at: entry.at.clone(),
                who: entry.actor.clone(),
                title: entry.action.clone(),
                badge: if entry.success { "ok" } else { "err" },
                status: String::new(),
                body: entry.detail.clone(),
            }),
        "jobs" => tasks
            .iter()
            .find(|task| task.job.id == pick.id)
            .map(|task| Detail {
                at: task.job.created_at.clone(),
                who: task.site.clone(),
                title: t.job_kind(&task.job.job_type).to_owned(),
                badge: if task.failed { "err" } else { "off" },
                status: t.job_status(&task.job.status).to_owned(),
                body: task.job.log_output.clone(),
            }),
        _ => happened
            .iter()
            .find(|event| event.id == pick.id)
            .map(|event| Detail {
                at: event.at.clone(),
                who: event.source.clone(),
                title: event.message.lines().next().unwrap_or_default().to_owned(),
                badge: match event.severity.as_str() {
                    "critical" => "err",
                    "warning" => "warn",
                    _ => "info",
                },
                status: event.severity.clone(),
                body: event.message.clone(),
            }),
    };
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&EventsTemplate::of(
        frame, "events", tab, pick.id, detail, happened, entries, tasks,
    ))
}

#[derive(serde::Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn mark_read(State(state): State<AppState>, _request: Protected<Nothing>) -> Page {
    events::mark_all_read(&state.pool).await?;
    redirect("/admin/events")
}

/// One CSV cell. A leading `=`, `+`, `-` or `@` would run as a formula in a
/// spreadsheet, so it is written after an apostrophe.
fn cell(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

/// The whole audit log as a download.
pub(super) async fn audit_csv(_user: CurrentUser, State(state): State<AppState>) -> Page {
    let mut text = String::from("at,actor,action,detail,success\r\n");
    for entry in audit::latest(&state.pool, i64::MAX).await? {
        text.push_str(&format!(
            "{},{},{},{},{}\r\n",
            cell(&entry.at),
            cell(&entry.actor),
            cell(&entry.action),
            cell(&entry.detail),
            entry.success
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"acpalius-audit.csv\"",
            ),
        ],
        text,
    )
        .into_response())
}
