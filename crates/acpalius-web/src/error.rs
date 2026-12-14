//! Unexpected failures of the panel itself: logged in full, shown as nothing.

use acpalius_core::auth::AuthError;
use acpalius_core::db::DbError;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug, thiserror::Error)]
pub(crate) enum AppError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("page rendering failed: {0}")]
    Render(#[from] askama::Error),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error("QR code could not be drawn: {0}")]
    Qr(#[from] qrcode::types::QrError),
    #[error("background task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!(error = %self, "request failed");
        (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response()
    }
}
