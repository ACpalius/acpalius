//! The Logs tab: the end of the site's web server and PHP logs, and emptying
//! one of them.
//! The page names a source from a fixed list; the daemon reads the file (the
//! web server's as root from its own folder, the PHP logs as the site's user,
//! never following a link), so no path ever comes from here.

use std::time::Duration;

use acpalius_core::files::{FileAction, SearchQuery};
use acpalius_core::ipc::ErrorCode;
use acpalius_core::logs::{LogLines, LogRequest, LogSource, MAX_LOG_BYTES};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;
use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde::Deserialize;
use tokio::io::AsyncReadExt;

use super::site::SiteTemplate;
use super::{Page, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n::{self, Texts};
use crate::ipc_client::{self, FileFailure};
use crate::state::AppState;

/// Reading a log is a read of at most a few megabytes.
const WAIT: Duration = Duration::from_secs(15);
/// Seconds between automatic refreshes the page offers; 0 is off.
const AUTO: [u16; 4] = [0, 5, 15, 30];

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/logs", get(tab))
        .route("/sites/{id}/logs/view", get(view))
        .route("/sites/{id}/logs/download", get(download))
        .route("/sites/{id}/logs/clear", post(clear))
}

#[derive(Deserialize, Default)]
struct LogQuery {
    #[serde(default)]
    source: String,
    #[serde(default)]
    lines: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    auto: String,
    #[serde(default)]
    error: String,
}

/// What the page shows, and what it needs to ask again.
pub(super) struct LogView {
    pub source: &'static str,
    pub lines: u16,
    pub q: String,
    pub auto: u16,
    pub text: String,
    /// `ok`, `empty`, `missing`, `refused` or `unavailable`.
    pub state: &'static str,
    /// The filter was not accepted and is not applied.
    pub filter_refused: bool,
    pub sources: Vec<(&'static str, &'static str)>,
    pub line_choices: Vec<u16>,
    pub auto_choices: Vec<u16>,
}

fn source_label(t: &Texts, source: LogSource) -> &'static str {
    match source {
        LogSource::OpenrestyAccess => t.log_access,
        LogSource::OpenrestyError => t.log_error,
        LogSource::PhpFpm => t.log_php_fpm,
        LogSource::PhpError => t.log_php_error,
    }
}

/// The request a query describes: unknown values fall back to the defaults.
struct Parsed {
    source: LogSource,
    lines: LogLines,
    filter: Option<SearchQuery>,
    filter_refused: bool,
    q: String,
    auto: u16,
}

fn parse(query: &LogQuery) -> Parsed {
    let source = LogSource::from_key(&query.source).unwrap_or(LogSource::OpenrestyAccess);
    let lines = query
        .lines
        .parse()
        .ok()
        .and_then(|count| LogLines::new(count).ok())
        .unwrap_or(LogLines::DEFAULT);
    let q = query.q.trim();
    let (filter, filter_refused) = if q.is_empty() {
        (None, false)
    } else {
        match SearchQuery::parse(q) {
            Ok(filter) => (Some(filter), false),
            Err(_) => (None, true),
        }
    };
    let auto = query
        .auto
        .parse()
        .ok()
        .filter(|seconds| AUTO.contains(seconds))
        .unwrap_or(0);
    Parsed {
        source,
        lines,
        q: if filter_refused {
            String::new()
        } else {
            q.to_owned()
        },
        filter,
        filter_refused,
        auto,
    }
}

async fn fetch(
    state: &AppState,
    site: SiteId,
    request: LogRequest,
) -> Result<String, &'static str> {
    let action = FileAction::Log { request };
    let mut nothing = tokio::io::empty();
    let asked = ipc_client::files(&state.daemon_socket, site, action, &mut nothing, 0);
    let answer = match tokio::time::timeout(WAIT, asked).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(FileFailure::Daemon {
            code: ErrorCode::NotFound,
            ..
        })) => return Err("missing"),
        Ok(Err(FileFailure::Daemon {
            code: ErrorCode::Refused,
            ..
        })) => return Err("refused"),
        _ => return Err("unavailable"),
    };
    let mut bytes = Vec::new();
    // The daemon keeps to the limit; so does what is accepted here.
    answer
        .body
        .take(MAX_LOG_BYTES as u64 + 1024)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "unavailable")?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn load(state: &AppState, site: &Site, t: &Texts, query: &LogQuery) -> LogView {
    let parsed = parse(query);
    let request = LogRequest {
        source: parsed.source,
        lines: Some(parsed.lines),
        filter: parsed.filter,
    };
    let (text, state_name) = match fetch(state, site.id, request).await {
        Ok(text) if text.is_empty() => (text, "empty"),
        Ok(text) => (text, "ok"),
        Err(code) => (String::new(), code),
    };
    LogView {
        source: parsed.source.key(),
        lines: parsed.lines.get(),
        q: parsed.q,
        auto: parsed.auto,
        text,
        state: state_name,
        filter_refused: parsed.filter_refused,
        sources: LogSource::ALL
            .into_iter()
            .map(|source| (source.key(), source_label(t, source)))
            .collect(),
        line_choices: LogLines::CHOICES.to_vec(),
        auto_choices: AUTO.to_vec(),
    }
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let t = i18n::from_request(&headers);
    let logs = load(&state, &site, t, &query).await;
    let mut page = SiteTemplate::new(&state, user, &headers, site, "logs", &query.error).await?;
    page.logs = Some(logs);
    render(&page)
}

/// Only the log, for htmx to put in place of the old one.
#[derive(Template)]
#[template(path = "web/site/logs_view.html")]
struct ViewTemplate {
    t: &'static Texts,
    site_id: SiteId,
    logs: LogView,
}

async fn view(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let t = i18n::from_request(&headers);
    render(&ViewTemplate {
        t,
        site_id: site.id,
        logs: load(&state, &site, t, &query).await,
    })
}

#[derive(Deserialize)]
struct ClearForm {
    source: String,
}

/// Empties one log of the site. A POST, so a role that may only look cannot.
async fn clear(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<ClearForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let Some(source) = LogSource::from_key(&request.form.source) else {
        return not_found();
    };
    let mut nothing = tokio::io::empty();
    let action = FileAction::LogClear { source };
    let asked = ipc_client::files(&state.daemon_socket, site.id, action, &mut nothing, 0);
    let done = matches!(tokio::time::timeout(WAIT, asked).await, Ok(Ok(_)));
    audit::record(
        &state,
        request.user.username.as_str(),
        "logs.clear",
        &format!("site {} {}", site.id, source.key()),
        done,
    )
    .await;
    let tail = if done { "done=1" } else { "error=daemon" };
    redirect(&format!(
        "/sites/{}/logs?source={}&{tail}",
        site.id,
        source.key()
    ))
}

async fn download(
    _: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let parsed = parse(&query);
    let request = LogRequest {
        source: parsed.source,
        // As much of the end as one answer holds.
        lines: None,
        filter: parsed.filter,
    };
    let text = match fetch(&state, site.id, request).await {
        Ok(text) => text,
        Err("missing") => return not_found(),
        Err("refused") => return Ok(StatusCode::FORBIDDEN.into_response()),
        Err(_) => return Ok(StatusCode::BAD_GATEWAY.into_response()),
    };
    let name = format!("{}-{}", site.site_user, parsed.source.file_name());
    let disposition = format!("attachment; filename=\"{name}\"");
    let mut response = text.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}
