//! The history of updates and moves: a list on their pages, each run opened
//! in a dialog, downloaded or deleted.

use std::time::Duration;

use acpalius_core::admin::{RunKind, RunsAction};
use acpalius_core::files::stamp;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::order_within;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect};

const WAIT: Duration = Duration::from_secs(20);
/// More than this of one log is not put together.
const MOST: usize = 4 * 1024 * 1024;

pub(super) struct Entry {
    pub id: u64,
    pub when: String,
    pub size: String,
}

/// `2027-01-01 10:29 UTC`.
fn when(id: u64) -> String {
    let s = stamp(i64::try_from(id).unwrap_or(0));
    format!(
        "{}-{}-{} {}:{} UTC",
        &s[..4],
        &s[4..6],
        &s[6..8],
        &s[9..11],
        &s[11..13]
    )
}

/// The kept runs of a kind; empty also when the daemon does not answer.
pub(super) async fn history(state: &AppState, kind: RunKind) -> Vec<Entry> {
    let request = DaemonRequest::Runs {
        action: RunsAction::List { kind },
    };
    match ipc_client::request(&state.daemon_socket, request, WAIT).await {
        Some(DaemonResponse::Runs { runs, .. }) => runs
            .into_iter()
            .map(|run| Entry {
                id: run.id,
                when: when(run.id),
                size: format!("{} KB", run.size.div_ceil(1024)),
            })
            .collect(),
        _ => Vec::new(),
    }
}

async fn whole(state: &AppState, kind: RunKind, id: u64) -> Option<String> {
    let (mut log, mut from) = (String::new(), 0);
    loop {
        let request = DaemonRequest::Runs {
            action: RunsAction::Read { kind, id, from },
        };
        let Some(DaemonResponse::Runs { text, next, .. }) =
            ipc_client::request(&state.daemon_socket, request, WAIT).await
        else {
            return None;
        };
        log.push_str(&text);
        match next {
            Some(next) if next > from && log.len() < MOST => from = next,
            _ => return Some(log),
        }
    }
}

fn kind(name: &str) -> Option<RunKind> {
    [RunKind::Update, RunKind::Packages, RunKind::Move]
        .into_iter()
        .find(|kind| kind.name() == name)
}

fn page_of(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Update | RunKind::Packages => super::updates::PAGE,
        RunKind::Move => super::migrate::PAGE,
    }
}

#[derive(askama::Template)]
#[template(path = "web/admin/run.html")]
struct RunTemplate {
    t: &'static crate::i18n::Texts,
    csrf: Option<String>,
    kind: &'static str,
    id: u64,
    when: String,
    log: Option<String>,
}

/// The inside of the dialog.
pub(super) async fn show(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, u64)>,
) -> Page {
    let Some(kind) = kind(&name) else {
        return redirect("/admin/updates?error=invalid");
    };
    crate::ui::render(&RunTemplate {
        t: crate::i18n::from_request(&headers),
        csrf: Some(user.csrf),
        kind: kind.name(),
        id,
        when: when(id),
        log: whole(&state, kind, id).await,
    })
}

pub(super) async fn download(
    _user: CurrentUser,
    State(state): State<AppState>,
    Path((name, id)): Path<(String, u64)>,
) -> Response {
    let found = match kind(&name) {
        Some(kind) => whole(&state, kind, id).await.map(|log| (kind, log)),
        None => None,
    };
    let Some((kind, log)) = found else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    let file = format!("attachment; filename=\"acpalius-{}-{id}.log\"", kind.name());
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
            (header::CONTENT_DISPOSITION, file),
        ],
        log,
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn delete(
    State(state): State<AppState>,
    Path((name, id)): Path<(String, u64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(kind) = kind(&name) else {
        return redirect("/admin/updates?error=invalid");
    };
    let order = DaemonRequest::Runs {
        action: RunsAction::Delete { kind, id },
    };
    let what = format!("{} {}", kind.name(), when(id));
    order_within(
        &state,
        &request.user,
        page_of(kind),
        "log.delete",
        &what,
        order,
        WAIT,
    )
    .await
}
