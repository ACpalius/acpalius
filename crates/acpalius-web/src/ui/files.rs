//! The file manager's requests. The page itself is a tab of the site; these
//! hand each operation to the daemon, which runs it as the site's user.

use std::io;

use acpalius_core::auth::token_digest;
use acpalius_core::db::{self, DbError};
use acpalius_core::files::{
    ChmodScope, FileAction, FilePath, MAX_EDIT_BYTES, SearchQuery, sanitize_name,
};
use acpalius_core::ipc::ErrorCode;
use acpalius_core::validation::SiteId;
use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::TryStreamExt;
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use tokio_util::io::{ReaderStream, StreamReader};

use super::parse_site_id;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client::{self, FileFailure, FileResponse};
use crate::state::AppState;

/// Largest listing, and largest description of one operation.
const MAX_LIST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ACTION_BYTES: usize = 48 * 1024;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/fs/list", get(list))
        .route("/sites/{id}/fs/file", get(download).put(upload))
        .route("/sites/{id}/fs/op", post(operate))
        .route("/sites/{id}/fs/text", get(text))
        .route("/sites/{id}/fs/check", post(check))
        .route("/sites/{id}/fs/search", get(search))
        .route("/sites/{id}/permissions", post(reset_permissions))
}

fn refuse(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn failed(failure: FileFailure) -> Response {
    match failure {
        FileFailure::Unavailable => refuse(StatusCode::BAD_GATEWAY, "unavailable", ""),
        FileFailure::Daemon { code, message } => {
            let (status, code) = match code {
                ErrorCode::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                ErrorCode::Conflict => (StatusCode::CONFLICT, "exists"),
                ErrorCode::Refused => (StatusCode::FORBIDDEN, "refused"),
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "failed"),
            };
            refuse(status, code, &message)
        }
    }
}

fn invalid() -> Response {
    refuse(StatusCode::BAD_REQUEST, "invalid", "")
}

/// Scripts send the token in a header, which another site cannot set.
fn require_token(user: &CurrentUser, headers: &HeaderMap) -> Result<(), Response> {
    let sent = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if token_digest(sent) == token_digest(&user.csrf) {
        Ok(())
    } else {
        Err(refuse(StatusCode::FORBIDDEN, "refused", "csrf"))
    }
}

async fn known_site(state: &AppState, id: &str) -> Result<SiteId, Response> {
    let missing = || refuse(StatusCode::NOT_FOUND, "not_found", "");
    let id = parse_site_id(id).ok_or_else(missing)?;
    match db::get_site(&state.pool, id).await {
        Ok(_) => Ok(id),
        Err(DbError::NotFound) => Err(missing()),
        Err(error) => {
            tracing::error!(%error, "file request failed");
            Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, "failed", ""))
        }
    }
}

#[derive(Deserialize)]
struct At {
    #[serde(default)]
    path: String,
}

/// An operation that sends nothing along.
async fn ask(state: &AppState, site: SiteId, action: FileAction) -> Result<FileResponse, Response> {
    ipc_client::files(
        &state.daemon_socket,
        site,
        action,
        &mut tokio::io::empty(),
        0,
    )
    .await
    .map_err(failed)
}

#[derive(Deserialize)]
struct Nothing {}

/// Gives the project folder back to the site's account and sets what a web
/// application expects: folders 755, files 644.
async fn reset_permissions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Result<Response, Response> {
    let site = known_site(&state, &id).await?;
    let domain = db::get_site(&state.pool, site)
        .await
        .map_err(|_| invalid())?
        .domain;
    let folder = FilePath::parse(&format!("htdocs/{}", domain.as_str())).map_err(|_| invalid())?;
    let chmod = |mode, scope| FileAction::Chmod {
        path: folder.clone(),
        mode,
        recursive: true,
        scope,
    };
    let steps = [
        FileAction::Repair {
            paths: vec![folder.clone()],
            recursive: true,
        },
        chmod(0o755, ChmodScope::Dirs),
        chmod(0o644, ChmodScope::Files),
    ];
    let mut done = true;
    for step in steps {
        if ask(&state, site, step).await.is_err() {
            done = false;
            break;
        }
    }
    crate::audit::record(
        &state,
        request.user.username.as_str(),
        "files.reset_permissions",
        &format!("site {site}"),
        done,
    )
    .await;
    let error = if done { "" } else { "?error=refused" };
    Ok(axum::response::Redirect::to(&format!("/sites/{site}/settings{error}")).into_response())
}

async fn list(
    _: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(at): Query<At>,
) -> Result<Response, Response> {
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&at.path).map_err(|_| invalid())?;
    let answer = ask(&state, site, FileAction::List { path }).await?;
    let mut bytes = Vec::new();
    answer
        .body
        .take(MAX_LIST_BYTES)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| failed(FileFailure::Unavailable))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

/// `filename*` of `Content-Disposition`, percent encoded.
fn encoded(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Always an attachment of unknown type: a page stored in a site must never
/// run as part of the panel.
async fn download(
    _: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(at): Query<At>,
) -> Result<Response, Response> {
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&at.path).map_err(|_| invalid())?;
    let name = path.as_str().rsplit('/').next().unwrap_or_default();
    let disposition = format!("attachment; filename*=UTF-8''{}", encoded(name));
    let answer = ask(&state, site, FileAction::Read { path }).await?;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CONTENT_LENGTH, answer.len.to_string()),
    ];
    let body = Body::from_stream(ReaderStream::new(answer.body));
    Ok((headers, body).into_response())
}

/// The request body becomes the file, streamed through without being held.
async fn upload(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(at): Query<At>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    require_token(&user, &headers)?;
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&at.path).map_err(|_| invalid())?;
    let path = clean_name(&path).ok_or_else(invalid)?;
    let length: u64 = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(invalid)?;
    tracing::info!(user = %user.username, site_id = %site, %path, length, "file upload");
    let stream = body.into_data_stream().map_err(io::Error::other);
    let mut reader = StreamReader::new(stream);
    let written = ipc_client::files(
        &state.daemon_socket,
        site,
        FileAction::Write { path: path.clone() },
        &mut reader,
        length,
    )
    .await;
    crate::audit::record(
        &state,
        user.username.as_str(),
        "files.write",
        &format!("site {site}: {path}"),
        written.is_ok(),
    )
    .await;
    written.map_err(failed)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn operate(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Response> {
    require_token(&user, &headers)?;
    let site = known_site(&state, &id).await?;
    if body.len() > MAX_ACTION_BYTES {
        return Err(invalid());
    }
    let action: FileAction = serde_json::from_slice(&body).map_err(|_| invalid())?;
    // Reading and writing contents have their own requests.
    if action.reads_only() || matches!(action, FileAction::Write { .. }) {
        return Err(invalid());
    }
    tracing::info!(user = %user.username, site_id = %site, ?action, "file change");
    let entry = audited(site, &action);
    let reports = matches!(
        action,
        FileAction::Extract { .. } | FileAction::Repair { .. }
    );
    let result = ask(&state, site, action).await;
    if let Some((name, detail)) = entry {
        crate::audit::record(
            &state,
            user.username.as_str(),
            name,
            &detail,
            result.is_ok(),
        )
        .await;
    }
    let answer = result?;
    if reports {
        let bytes = read_all(answer, MAX_REPORT_BYTES).await?;
        return Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response());
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What the Events page shows of a change: deleting, changing modes or
/// owners, unpacking. Saving is noted where the bytes arrive.
fn audited(site: SiteId, action: &FileAction) -> Option<(&'static str, String)> {
    let list = |paths: &[FilePath]| {
        paths
            .iter()
            .take(5)
            .map(FilePath::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    Some(match action {
        FileAction::Delete { paths } => ("files.delete", format!("site {site}: {}", list(paths))),
        FileAction::Chmod {
            path,
            mode,
            recursive,
            ..
        } => (
            "files.chmod",
            format!(
                "site {site}: {path} {mode:04o}{}",
                if *recursive { " recursive" } else { "" }
            ),
        ),
        FileAction::Repair { paths, recursive } => (
            "files.repair",
            format!(
                "site {site}: {}{}",
                list(paths),
                if *recursive { " recursive" } else { "" }
            ),
        ),
        FileAction::Extract { path, to, .. } => {
            ("files.extract", format!("site {site}: {path} to {to}"))
        }
        _ => return None,
    })
}

/// The new name of an upload, made safe, in the same folder.
fn clean_name(path: &FilePath) -> Option<FilePath> {
    let (folder, name) = match path.as_str().rsplit_once('/') {
        Some((folder, name)) => (format!("{folder}/"), name),
        None => (String::new(), path.as_str()),
    };
    FilePath::parse(&format!("{folder}{}", sanitize_name(name)?)).ok()
}

const MAX_REPORT_BYTES: u64 = 64 * 1024;

async fn read_all(answer: FileResponse, limit: u64) -> Result<Vec<u8>, Response> {
    let mut bytes = Vec::new();
    answer
        .body
        .take(limit)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| failed(FileFailure::Unavailable))?;
    Ok(bytes)
}

/// A text file for the editor: refused when it is too large or is binary.
async fn text(
    _: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(at): Query<At>,
) -> Result<Response, Response> {
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&at.path).map_err(|_| invalid())?;
    let answer = ask(&state, site, FileAction::Read { path }).await?;
    let size = answer.len;
    if size > MAX_EDIT_BYTES {
        return Ok(Json(json!({ "error": "too_large", "size": size })).into_response());
    }
    let bytes = read_all(answer, MAX_EDIT_BYTES).await?;
    // A null byte is never text; a file that is not UTF-8 would be damaged
    // by saving it back.
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            Ok(Json(json!({ "text": text, "size": size })).into_response())
        }
        _ => Ok(Json(json!({ "error": "binary", "size": size })).into_response()),
    }
}

/// The text in the body is checked as the file at `path`; nothing is saved.
async fn check(
    user: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(at): Query<At>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Response> {
    require_token(&user, &headers)?;
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&at.path).map_err(|_| invalid())?;
    let length: u64 = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(invalid)?;
    if length > MAX_EDIT_BYTES {
        return Err(refuse(StatusCode::PAYLOAD_TOO_LARGE, "too_large", ""));
    }
    let stream = body.into_data_stream().map_err(io::Error::other);
    let mut reader = StreamReader::new(stream);
    let answer = ipc_client::files(
        &state.daemon_socket,
        site,
        FileAction::Check { path },
        &mut reader,
        length,
    )
    .await
    .map_err(failed)?;
    let bytes = read_all(answer, MAX_REPORT_BYTES).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

#[derive(Deserialize)]
struct Find {
    #[serde(default)]
    path: String,
    q: String,
    #[serde(default)]
    content: bool,
}

async fn search(
    _: CurrentUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(find): Query<Find>,
) -> Result<Response, Response> {
    let site = known_site(&state, &id).await?;
    let path = FilePath::parse(&find.path).map_err(|_| invalid())?;
    let query = SearchQuery::parse(&find.q).map_err(|_| invalid())?;
    let answer = ask(
        &state,
        site,
        FileAction::Search {
            path,
            query,
            content: find.content,
        },
    )
    .await?;
    let bytes = read_all(answer, MAX_LIST_BYTES).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}
