//! Checks that apply to every request, and headers for every response.

use std::net::{IpAddr, SocketAddr};

use acpalius_core::admin::PANEL_DOMAIN_SETTING;
use acpalius_core::db::config;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::peer::Proxied;
use crate::state::AppState;

const HEADERS: [(&str, &str); 5] = [
    (
        "content-security-policy",
        // data: images stay allowed for small inline icons; blob: shows an image
        // the file manager fetched itself, in an <img>, where an SVG runs no script.
        "default-src 'self'; img-src 'self' data: blob:; frame-ancestors 'none'; form-action 'self'; \
         base-uri 'none'; object-src 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "same-origin"),
    ("cache-control", "no-store"),
];

/// Reached directly, the panel answers to `localhost` and to an IP address,
/// which is how a new server is signed in to (`https://IP:8870`). A page on
/// another domain that resolves to the server (DNS rebinding) sends its own
/// name, which is neither, and is refused.
fn is_direct_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or("", |(name, _)| name),
        None => match host.matches(':').count() {
            // `name:port`, or a bare name.
            0 | 1 => host.split_once(':').map_or(host, |(name, _)| name),
            // An unbracketed IPv6 address has no port.
            _ => host,
        },
    };
    name == "localhost" || name.parse::<IpAddr>().is_ok()
}

/// The panel's public name, if one is set.
async fn panel_domain(state: &AppState) -> Option<String> {
    config::setting(&state.pool, PANEL_DOMAIN_SETTING)
        .await
        .unwrap_or_else(|error| {
            tracing::error!(%error, "cannot read the panel's name");
            None
        })
}

pub async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let mut response = check(&state, request, next).await;
    for (name, value) in HEADERS {
        // A handler that chose how long something may be kept (the fonts) keeps its say.
        if name == "cache-control" && response.headers().contains_key(name) {
            continue;
        }
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Marks a request that reached the panel's own listener over TLS.
#[derive(Debug, Clone, Copy)]
pub struct DirectTls;

/// Cookies given out over TLS are never sent without it.
fn secure_cookies(response: &mut Response) {
    let secured: Vec<HeaderValue> = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| {
            let value = value.to_str().ok()?;
            // The session cookie takes the name that only this host can set.
            let value = match value.strip_prefix("acp_session=") {
                Some(rest) => format!("__Host-acp_session={rest}; Secure"),
                None => format!("{value}; Secure"),
            };
            HeaderValue::from_str(&value).ok()
        })
        .collect();
    if !secured.is_empty() {
        response.headers_mut().remove(header::SET_COOKIE);
        for value in secured {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
}

async fn check(state: &AppState, mut request: Request, next: Next) -> Response {
    let proxied = request.extensions().get::<Proxied>().is_some();
    let direct_tls = request.extensions().get::<DirectTls>().is_some();
    let headers = request.headers();
    let text = |name: header::HeaderName| headers.get(name).and_then(|value| value.to_str().ok());
    let host = text(header::HOST).unwrap_or_default().to_owned();
    let origin = headers
        .get(header::ORIGIN)
        .map(|value| value.to_str().ok().map(str::to_owned));

    let expected = if proxied {
        // Through OpenResty: only the configured name, over TLS, and the
        // address of the visitor as the proxy saw it.
        if panel_domain(state).await.as_deref() != Some(host.as_str()) {
            return StatusCode::MISDIRECTED_REQUEST.into_response();
        }
        let visitor = headers
            .get("x-real-ip")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<IpAddr>().ok());
        let Some(visitor) = visitor else {
            return StatusCode::FORBIDDEN.into_response();
        };
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(visitor, 0)));
        format!("https://{host}")
    } else {
        if !is_direct_host(&host) {
            return StatusCode::MISDIRECTED_REQUEST.into_response();
        }
        let scheme = if direct_tls { "https" } else { "http" };
        format!("{scheme}://{host}")
    };

    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes
        && let Some(origin) = origin
        && origin.as_deref() != Some(expected.as_str())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    if proxied || direct_tls {
        secure_cookies(&mut response);
    }
    response
}
