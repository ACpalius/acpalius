//! The file manager's requests. The page itself is a tab of the site; these
//! hand each operation to the daemon, which runs it as the site's user.

use std::io;

use acpalius_core::auth::token_digest;
use acpalius_core::db::{self, DbError};
use acpalius_core::files::{FileAction, FilePath};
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
use crate::auth::session::CurrentUser;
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
    let length: u64 = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(invalid)?;
    tracing::info!(user = %user.username, site_id = %site, %path, length, "file upload");
    let stream = body.into_data_stream().map_err(io::Error::other);
    let mut reader = StreamReader::new(stream);
    ipc_client::files(
        &state.daemon_socket,
        site,
        FileAction::Write { path },
        &mut reader,
        length,
    )
    .await
    .map_err(failed)?;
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
    ask(&state, site, action).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
