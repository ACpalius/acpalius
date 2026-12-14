//! Checks that apply to every request, and headers for every response.

use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

const HEADERS: [(&str, &str); 5] = [
    (
        "content-security-policy",
        // data: images are the arrows and check marks inside Tabler's CSS.
        "default-src 'self'; img-src 'self' data:; frame-ancestors 'none'; form-action 'self'; \
         base-uri 'none'; object-src 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "same-origin"),
    ("cache-control", "no-store"),
];

/// The panel only answers to loopback names. A page on another domain that
/// resolves to 127.0.0.1 (DNS rebinding) sends its own name and is refused.
fn is_local_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or("", |(name, _)| name),
        None => host.split_once(':').map_or(host, |(name, _)| name),
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

pub async fn guard(request: Request, next: Next) -> Response {
    let mut response = check(request, next).await;
    for (name, value) in HEADERS {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    response
}

async fn check(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !is_local_host(host) {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes
        && let Some(origin) = headers.get(header::ORIGIN)
        && origin.to_str().ok() != Some(&format!("http://{host}"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}
