//! A public demonstration: everything can be looked at, nothing changed.
//! Compiled only with `--features demo`; a real server never has this code.

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

pub(crate) async fn read_only(request: Request, next: Next) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if reads || matches!(request.uri().path(), "/login" | "/logout") {
        return next.run(request).await;
    }
    (StatusCode::FORBIDDEN, "This is a read-only demo.").into_response()
}
