//! Browser sessions: a random token in an `HttpOnly` cookie, its digest in
//! the database, and a CSRF token that every form must send back.

use acpalius_core::auth::{
    AuthError, hash_password, random_token, token_digest, verify_password, verify_totp,
};
use acpalius_core::db::accounts::{self, User};
use acpalius_core::models::Role;
use acpalius_core::validation::{SiteId, Username};
use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::unix_now;
use crate::audit;
use crate::error::AppError;
use crate::state::AppState;

const COOKIE: &str = "acp_session";
const LIFETIME_SECS: i64 = 12 * 60 * 60;

/// The value of one cookie.
pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
}

fn session_cookie(value: &str, max_age: i64) -> String {
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}")
}

/// A logged in account. Requests without one are sent to the login page, and
/// a site manager outside their sites is refused here, so no handler can
/// forget to ask.
pub struct CurrentUser {
    pub(crate) id: i64,
    pub username: Username,
    pub role: Role,
    pub csrf: String,
    token_hash: String,
}

impl CurrentUser {
    /// Identifies this session, to keep it while others are ended.
    pub(crate) fn token_hash(&self) -> &str {
        &self.token_hash
    }

    pub(crate) fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }
}

/// Parts of a site a site manager may use. Anything not named is refused, so
/// a new page is closed to them until it is added here.
const MANAGER_AREAS: [&str; 15] = [
    "",
    "status",
    "usage",
    "retry",
    "domain",
    "php",
    "ssh",
    "ssh-keys",
    "files",
    "fs",
    "databases",
    "cache",
    "security",
    "ssl",
    "dns",
];
const PLANNED_AREAS: [&str; 2] = ["cron", "logs"];

/// What a site manager asks for.
enum Target {
    /// Their own login and the list of their sites.
    Own,
    Site(SiteId),
    Denied,
}

fn manager_target(method: &Method, path: &str) -> Target {
    let mut parts = path.trim_start_matches('/').split('/');
    let first = parts.next().unwrap_or_default();
    match first {
        "" | "daemon" if method == Method::GET => Target::Own,
        "logout" | "account" => Target::Own,
        // Their own second factor.
        "security" if method == Method::POST => Target::Own,
        "sites" => match parts.next() {
            None | Some("") if method == Method::GET => Target::Own,
            None | Some("") if method == Method::POST => Target::Own,
            None | Some("") => Target::Denied,
            Some(id) => {
                let area = parts.next().unwrap_or_default();
                let open = MANAGER_AREAS.contains(&area) || PLANNED_AREAS.contains(&area);
                // Read as it is sent: an escaped or odd spelling is refused.
                match id.parse().ok().and_then(|id| SiteId::new(id).ok()) {
                    Some(id) if open => Target::Site(id),
                    _ => Target::Denied,
                }
            }
        },
        _ => Target::Denied,
    }
}

fn to_login(headers: &HeaderMap) -> Response {
    // htmx would otherwise swap the login page into a fragment.
    if headers.contains_key("hx-request") {
        (StatusCode::UNAUTHORIZED, [("hx-redirect", "/login")]).into_response()
    } else {
        Redirect::to("/login").into_response()
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let Some(token) = cookie(&parts.headers, COOKIE) else {
            return Err(to_login(&parts.headers));
        };
        let token_hash = token_digest(token);
        match accounts::find_session(&state.pool, &token_hash, unix_now()).await {
            Ok(Some(session)) => {
                if session.role != Role::Admin {
                    let allowed = match manager_target(&parts.method, parts.uri.path()) {
                        Target::Own => true,
                        Target::Site(id) => {
                            accounts::manages_site(&state.pool, session.user_id, id)
                                .await
                                .map_err(|error| AppError::from(error).into_response())?
                        }
                        Target::Denied => false,
                    };
                    if !allowed {
                        return Err(StatusCode::FORBIDDEN.into_response());
                    }
                }
                Ok(Self {
                    id: session.user_id,
                    username: session.username,
                    role: session.role,
                    csrf: session.csrf_token,
                    token_hash,
                })
            }
            Ok(None) => Err(to_login(&parts.headers)),
            Err(error) => Err(AppError::from(error).into_response()),
        }
    }
}

/// A form posted by a logged in user, with a matching CSRF token.
/// Every state changing page takes its input through this.
pub struct Protected<T> {
    pub user: CurrentUser,
    pub form: T,
}

#[derive(Deserialize)]
struct CsrfField {
    #[serde(rename = "_csrf", default)]
    token: String,
}

impl<T: DeserializeOwned> FromRequest<AppState> for Protected<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Response> {
        let (mut parts, body) = request.into_parts();
        let user = CurrentUser::from_request_parts(&mut parts, state).await?;
        let body = Bytes::from_request(Request::from_parts(parts, body), state)
            .await
            .map_err(IntoResponse::into_response)?;
        let sent = serde_urlencoded::from_bytes::<CsrfField>(&body)
            .map(|field| field.token)
            .unwrap_or_default();
        // Digests, so the comparison time says nothing about the token.
        if token_digest(&sent) != token_digest(&user.csrf) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        let form = serde_urlencoded::from_bytes(&body)
            .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
        Ok(Self { user, form })
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct Credentials {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

pub(crate) enum LoginOutcome {
    /// Carries the `Set-Cookie` value.
    Success(String),
    Refused,
    Limited,
}

async fn password_matches(
    state: &AppState,
    password: String,
    hash: String,
) -> Result<bool, AppError> {
    // Never closed, so acquiring cannot fail.
    let _permit = state.auth.hashing.acquire().await;
    Ok(tokio::task::spawn_blocking(move || verify_password(&password, &hash)).await?)
}

/// `None` when the password is too short or too long.
pub(crate) async fn hash_new_password(
    state: &AppState,
    password: String,
) -> Result<Option<String>, AppError> {
    // Never closed, so acquiring cannot fail.
    let _permit = state.auth.hashing.acquire().await;
    match tokio::task::spawn_blocking(move || hash_password(&password)).await? {
        Ok(hash) => Ok(Some(hash)),
        Err(AuthError::PasswordLength) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// True when two-factor login is off, or the code is valid and unused.
async fn second_factor_ok(state: &AppState, user: &User, code: &str) -> Result<bool, AppError> {
    let Some(secret) = &user.totp_secret else {
        return Ok(true);
    };
    let now = u64::try_from(unix_now()).unwrap_or(0);
    let Some(step) = verify_totp(secret, code, now) else {
        return Ok(false);
    };
    Ok(accounts::accept_totp_step(&state.pool, user.id, step).await?)
}

/// Why a logged in administrator may not change their own login.
pub(crate) enum Denied {
    Password,
    Code,
    Limited,
}

/// Asks for the password again, and the code if two-factor login is on, so a
/// borrowed session cannot change how the owner logs in.
pub(crate) async fn reauthenticate(
    state: &AppState,
    user: &CurrentUser,
    password: String,
    code: Option<&str>,
) -> Result<Result<User, Denied>, AppError> {
    // Its own key: guessing here must not lock the login page.
    let key = format!("password:{}", user.username);
    if !state.auth.logins.try_acquire(&key) {
        return Ok(Err(Denied::Limited));
    }
    let Some(account) = accounts::find_user(&state.pool, user.username.as_str()).await? else {
        return Ok(Err(Denied::Password));
    };
    if !password_matches(state, password, account.password_hash.clone()).await? {
        return Ok(Err(Denied::Password));
    }
    if let Some(code) = code
        && !second_factor_ok(state, &account, code).await?
    {
        return Ok(Err(Denied::Code));
    }
    state.auth.logins.clear(&key);
    Ok(Ok(account))
}

/// Every refusal looks the same, so nothing tells which part was wrong.
pub(crate) async fn log_in(
    state: &AppState,
    peer: &str,
    credentials: Credentials,
) -> Result<LoginOutcome, AppError> {
    let username = Username::parse(&credentials.username).ok();
    let by_address = format!("address:{peer}");
    let by_user = username.as_ref().map(|name| format!("user:{name}"));
    let logins = &state.auth.logins;
    if !logins.try_acquire(&by_address) {
        return Ok(LoginOutcome::Limited);
    }
    if let Some(key) = &by_user
        && !logins.try_acquire(key)
    {
        return Ok(LoginOutcome::Limited);
    }

    let user = match &username {
        Some(name) => accounts::find_user(&state.pool, name.as_str()).await?,
        None => None,
    };
    let hash = user.as_ref().map_or_else(
        || state.auth.dummy_hash.clone(),
        |user| user.password_hash.clone(),
    );
    let password_ok = password_matches(state, credentials.password, hash).await?;
    let tried = username.as_ref().map_or("?", |name| name.as_str());
    let Some(user) = user.filter(|_| password_ok) else {
        audit::record(state, tried, "login", peer, false).await;
        return Ok(LoginOutcome::Refused);
    };
    let now = unix_now();
    if !second_factor_ok(state, &user, &credentials.code).await? {
        audit::record(state, tried, "login", peer, false).await;
        return Ok(LoginOutcome::Refused);
    }

    logins.clear(&by_address);
    if let Some(key) = &by_user {
        logins.clear(key);
    }
    let token = random_token()?;
    accounts::create_session(
        &state.pool,
        user.id,
        &token_digest(&token),
        &random_token()?,
        now,
        LIFETIME_SECS,
    )
    .await?;
    audit::record(state, user.username.as_str(), "login", peer, true).await;
    Ok(LoginOutcome::Success(session_cookie(&token, LIFETIME_SECS)))
}

/// Returns the `Set-Cookie` value that clears the cookie.
pub(crate) async fn log_out(state: &AppState, user: &CurrentUser) -> Result<String, AppError> {
    accounts::delete_session(&state.pool, &user.token_hash).await?;
    Ok(session_cookie("", 0))
}
