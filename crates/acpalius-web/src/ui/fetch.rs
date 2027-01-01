//! The file import assistant of the file manager.

use std::time::Duration;

use acpalius_core::fetch::{
    FetchAction, FetchNote, FetchOrder, FetchState, fetch_url, name_from_url,
};
use acpalius_core::files::{FilePath, sanitize_name};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::validation::SiteId;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::{Page, parse_site_id, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/fetch", get(status).post(start))
        .route("/sites/{id}/fetch/cancel", post(cancel))
}

#[derive(askama::Template)]
#[template(path = "web/site/fetch.html")]
struct FetchTemplate {
    t: &'static crate::i18n::Texts,
    csrf: Option<String>,
    site: SiteId,
    state: FetchState,
    refused: bool,
    percent: Option<u64>,
    arrived: String,
    notes: Vec<&'static str>,
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

async fn show(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    site: SiteId,
    action: Option<FetchAction>,
) -> Page {
    let action = action.unwrap_or(FetchAction::Status { site_id: site });
    let request = DaemonRequest::Fetch { action };
    let reply = ipc_client::request(&state.daemon_socket, request, Duration::from_secs(20)).await;
    let (found, refused) = match reply {
        Some(DaemonResponse::Fetch { state }) => (state, false),
        _ => (FetchState::default(), true),
    };
    let t = crate::i18n::from_request(headers);
    let percent = found
        .total
        .filter(|total| *total > 0)
        .map(|total| (found.bytes.saturating_mul(100) / total).min(100));
    let arrived = match found.total {
        Some(total) => format!("{} / {}", megabytes(found.bytes), megabytes(total)),
        None => megabytes(found.bytes),
    };
    let notes = found
        .notes
        .iter()
        .map(|note| match note {
            FetchNote::Extracted => t.fetch_extracted,
            FetchNote::ExtractFailed => t.fetch_extract_failed,
            FetchNote::ScanQueued => t.fetch_scan_queued,
            FetchNote::ScanNotPossible => t.fetch_scan_not_possible,
        })
        .collect();
    render(&FetchTemplate {
        t,
        csrf: Some(user.csrf),
        site,
        state: found,
        refused,
        percent,
        arrived,
        notes,
    })
}

async fn status(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return super::not_found();
    };
    show(&state, user, &headers, site, None).await
}

#[derive(Deserialize)]
struct StartForm {
    url: String,
    folder: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    overwrite: String,
    #[serde(default)]
    extract: String,
    #[serde(default)]
    scan: String,
}

impl StartForm {
    fn order(&self) -> Option<FetchOrder> {
        let url = fetch_url(&self.url)?.to_owned();
        let name = match self.name.trim() {
            "" => name_from_url(&url)?,
            name => sanitize_name(name)?,
        };
        let folder = FilePath::parse(self.folder.trim().trim_matches('/')).ok()?;
        (!folder.is_root()).then(|| FetchOrder {
            url,
            folder,
            name,
            overwrite: self.overwrite == "on",
            extract: self.extract == "on",
            scan: self.scan == "on",
        })
    }
}

async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<StartForm>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return super::not_found();
    };
    let Some(order) = request.form.order() else {
        let t = crate::i18n::from_request(&headers);
        return render(&FetchTemplate {
            t,
            csrf: Some(request.user.csrf),
            site,
            state: FetchState::default(),
            refused: true,
            percent: None,
            arrived: String::new(),
            notes: Vec::new(),
        });
    };
    // The address may hold a password: the record names the file only.
    let what = format!("site {site}: {}/{}", order.folder.as_str(), order.name);
    let action = FetchAction::Start {
        site_id: site,
        order,
    };
    let user = request.user;
    audit::record(&state, user.username.as_str(), "files.fetch", &what, true).await;
    show(&state, user, &headers, site, Some(action)).await
}

#[derive(Deserialize)]
struct Nothing {}

async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = parse_site_id(&id) else {
        return super::not_found();
    };
    let action = FetchAction::Cancel { site_id: site };
    show(&state, request.user, &headers, site, Some(action)).await
}
