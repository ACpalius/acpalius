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
    /// A system event that can be marked as solved.
    event: Option<i64>,
}

page!("web/admin/events.html" EventsTemplate {
    tab: &'static str,
    selected: i64,
    detail: Option<Detail>,
    happened: Vec<(events::Event, usize, bool)>,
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
                event: None,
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
                event: None,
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
                event: Some(event.id),
            }),
    };
    let solved = events::resolved(&state.pool).await?;
    let happened = grouped(happened, &solved);
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&EventsTemplate::of(
        frame, "events", tab, pick.id, detail, happened, entries, tasks,
    ))
}

/// Newest notifications, for the bell in the header.
#[derive(askama::Template)]
#[template(path = "web/admin/recent.html")]
struct RecentTemplate {
    t: &'static crate::i18n::Texts,
    recent: Vec<(events::Event, usize, bool)>,
    more: bool,
}

const RECENT: usize = 5;

pub(super) async fn recent(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Page {
    let solved = events::resolved(&state.pool).await?;
    let mut recent = grouped(events::latest(&state.pool, SHOWN).await?, &solved);
    let more = recent.len() > RECENT;
    recent.truncate(RECENT);
    render(&RecentTemplate {
        t: crate::i18n::from_request(&headers),
        recent,
        more,
    })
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
    // Spreadsheets that split on `;` or tabs make new cells inside this one.
    let mut inner = String::with_capacity(text.len());
    let mut split = false;
    for c in text.chars() {
        if split && matches!(c, '=' | '+' | '-' | '@') {
            inner.push('\'');
        }
        split = matches!(c, ';' | '\t' | '\r' | '\n');
        inner.push(c);
    }
    format!("\"{guard}{}\"", inner.replace('"', "\"\""))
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

/// The same warning again and again is one row: the newest, how often it came,
/// and whether an administrator has marked it as solved.
fn grouped(
    events: Vec<events::Event>,
    solved: &std::collections::HashMap<(String, String), i64>,
) -> Vec<(events::Event, usize, bool)> {
    let mut rows: Vec<(events::Event, usize, bool)> = Vec::new();
    for event in events {
        match rows.iter_mut().find(|(seen, _, _)| {
            seen.source == event.source
                && seen.message == event.message
                && seen.severity == event.severity
        }) {
            Some((_, count, _)) => *count += 1,
            None => {
                let done = solved
                    .get(&(event.source.clone(), event.message.clone()))
                    .is_some_and(|up_to| event.id <= *up_to);
                rows.push((event, 1, done));
            }
        }
    }
    rows
}

#[derive(serde::Deserialize)]
pub(super) struct ResolveForm {
    id: i64,
}

pub(super) async fn resolve(
    State(state): State<AppState>,
    request: Protected<ResolveForm>,
) -> Page {
    match events::resolve(&state.pool, request.form.id).await {
        Ok(()) | Err(db::DbError::NotFound) => {}
        Err(error) => return Err(error.into()),
    }
    redirect("/admin/events")
}
