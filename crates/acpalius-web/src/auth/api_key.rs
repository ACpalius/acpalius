//! `Authorization: Bearer acp_…` for the REST API.

use std::net::SocketAddr;

use crate::auth::limit::address_key;
use acpalius_core::auth::{AuthError, random_token, token_digest};
use acpalius_core::db::accounts::{self, ApiKey};
use acpalius_core::models::ApiScope;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{Method, header};

use crate::api::ApiError;
use crate::state::AppState;

const PREFIX: &str = "acp_";

/// A new key. Only its digest is stored.
pub(crate) fn new_token() -> Result<String, AuthError> {
    Ok(format!("{PREFIX}{}", random_token()?))
}

/// A request carrying a key that is valid for its method and origin address.
pub struct ApiAuth(pub ApiKey);

impl FromRequestParts<AppState> for ApiAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let Some(token) = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
        else {
            return Err(ApiError::Unauthorized);
        };
        // Without a peer address no allow list can be honoured.
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip().to_canonical())
            .ok_or(ApiError::Unauthorized)?;
        let address = address_key(&peer.to_string());
        if state.auth.bad_keys.is_blocked(&address) {
            return Err(ApiError::TooManyRequests);
        }

        let key = if token.starts_with(PREFIX) {
            accounts::find_api_key(&state.pool, &token_digest(token)).await?
        } else {
            None
        };
        let allowed = key.filter(|key| {
            key.allowed_ips.is_empty() || key.allowed_ips.iter().any(|ip| ip.to_canonical() == peer)
        });
        let Some(key) = allowed else {
            state.auth.bad_keys.try_acquire(&address);
            return Err(ApiError::Unauthorized);
        };
        if !state.auth.api_calls.try_acquire(&key.id.to_string()) {
            return Err(ApiError::TooManyRequests);
        }
        let reads = matches!(parts.method, Method::GET | Method::HEAD);
        if !reads && key.scope != ApiScope::Write {
            return Err(ApiError::Forbidden);
        }
        accounts::touch_api_key(&state.pool, key.id).await?;
        Ok(Self(key))
    }
}
