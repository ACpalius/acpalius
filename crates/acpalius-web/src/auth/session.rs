//! Browser sessions: a random token in an `HttpOnly` cookie, its digest in
//! the database, and a CSRF token that every form must send back.

use acpalius_core::auth::{
    AuthError, hash_password, random_token, recovery_digest, token_digest, verify_password,
    verify_totp,
};
use std::time::Duration;

use acpalius_core::admin::{ROOT_LOGIN_SETTING, RootPassword};
use acpalius_core::db::accounts::{self, User};
use acpalius_core::db::{DbError, config};
use acpalius_core::db::{roles, support};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Permissions, Role};
use acpalius_core::validation::{SiteId, Username};
use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::limit::address_key;
use super::unix_now;
use crate::audit;
use crate::error::AppError;
use crate::ipc_client;
use crate::peer::Proxied;
use crate::security::DirectTls;
use crate::state::AppState;

const COOKIE: &str = "acp_session";
/// The name over TLS: a browser takes such a cookie only from this host, so a
/// neighbouring name cannot plant a session.
const SECURE_COOKIE: &str = "__Host-acp_session";
const LIFETIME_SECS: i64 = 12 * 60 * 60;
/// How many times the strict limit a name gets from all addresses together.
const NAME_LIMIT_TIMES: usize = 20;

/// The panel account the server's `root` login signs in as, when the
/// administrator has allowed that.
pub(crate) const ROOT_ACCOUNT: &str = "root";
/// What that account keeps as its password hash: not a hash at all, so no
/// panel password can ever match it. Its only way in is the system password.
pub(crate) const NO_PANEL_PASSWORD: &str = "!";
/// The daemon asks the system; a slow answer is a refusal.
const ROOT_CHECK_WAIT: Duration = Duration::from_secs(10);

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
    /// What the roles of the account add to its own sites; all, for an
    /// administrator.
    pub(crate) permissions: Permissions,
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
const MANAGER_AREAS: [&str; 25] = [
    "",
    "pointing",
    "settings",
    "metrics",
    "stats",
    "status",
    "usage",
    "retry",
    "domain",
    "php",
    "ssh",
    "ssh-keys",
    "ftp",
    "files",
    "fs",
    "fetch",
    "databases",
    "cache",
    "security",
    "ssl",
    "dns",
    "cron",
    "backups",
    "logs",
    "wordpress",
];

/// The parts of a site that may be read without being allowed to change the
/// site. What can hold a secret is not among them: the files, the logs and
/// the SSH keys.
const VIEW_AREAS: [&str; 14] = [
    "",
    "pointing",
    "settings",
    "metrics",
    "stats",
    "status",
    "usage",
    "php",
    "databases",
    "cache",
    "security",
    "ssl",
    "dns",
    "cron",
];

/// What a site manager asks for.
enum Target {
    /// Their own login and the list of their sites.
    Own,
    /// A site, and whether the part asked for is one a read-only role may open.
    Site(SiteId, bool),
    Denied,
}

/// Whether a request only reads.
fn reads(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

/// Whether `user` may open the part `area` of a site: `own` says it is one of
/// their sites. The same rule the guard of every request applies.
pub(crate) fn area_open(user: &CurrentUser, own: bool, area: &str) -> bool {
    user.is_admin()
        || (MANAGER_AREAS.contains(&area)
            && (own
                || user.permissions.edits_sites()
                || (user.permissions.views_sites() && VIEW_AREAS.contains(&area))))
}

fn manager_target(method: &Method, path: &str) -> Target {
    let mut parts = path.trim_start_matches('/').split('/');
    let first = parts.next().unwrap_or_default();
    match first {
        "" | "daemon" if method == Method::GET => Target::Own,
        "logout" | "account" | "search" => Target::Own,
        // Their own second factor.
        "security" if method == Method::POST => Target::Own,
        "sites" => match parts.next() {
            None | Some("") if method == Method::GET => Target::Own,
            None | Some("") if method == Method::POST => Target::Own,
            None | Some("") => Target::Denied,
            Some(id) => {
                let area = parts.next().unwrap_or_default();
                let open = MANAGER_AREAS.contains(&area);
                // Read as it is sent: an escaped or odd spelling is refused.
                match id.parse().ok().and_then(|id| SiteId::new(id).ok()) {
                    Some(id) if open => Target::Site(id, VIEW_AREAS.contains(&area)),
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
        let tls = parts.extensions.get::<DirectTls>().is_some()
            || parts.extensions.get::<Proxied>().is_some();
        let name = if tls { SECURE_COOKIE } else { COOKIE };
        let Some(token) = cookie(&parts.headers, name) else {
            return Err(to_login(&parts.headers));
        };
        let token_hash = token_digest(token);
        match accounts::find_session(&state.pool, &token_hash, unix_now()).await {
            Ok(Some(session)) => {
                let permissions = if session.role == Role::Admin {
                    Permissions::ALL
                } else {
                    roles::permissions_of(&state.pool, session.user_id)
                        .await
                        .map_err(|error| AppError::from(error).into_response())?
                };
                if session.role != Role::Admin {
                    let allowed = match manager_target(&parts.method, parts.uri.path()) {
                        Target::Own => true,
                        Target::Site(id, viewable) => {
                            // A role is only looked at when the site is not
                            // the account's own. Reading needs a read, in a
                            // part that holds no secret; changing needs the
                            // edit permission.
                            permissions.edits_sites()
                                || (permissions.views_sites() && viewable && reads(&parts.method))
                                || accounts::manages_site(&state.pool, session.user_id, id)
                                    .await
                                    .map_err(|error| AppError::from(error).into_response())?
                        }
                        Target::Denied => false,
                    };
                    if !allowed {
                        return Err(StatusCode::FORBIDDEN.into_response());
                    }
                }
                // Changes made through somebody else's account go under the
                // name of who really made them.
                if !reads(&parts.method) {
                    let actor = support::actor(&state.pool, &token_hash)
                        .await
                        .map_err(|error| AppError::from(error).into_response())?;
                    if !actor.is_empty() {
                        let what = format!("{}: {}", session.username.as_str(), parts.uri.path());
                        audit::record(state, &actor, "as", &what, true).await;
                    }
                }
                Ok(Self {
                    id: session.user_id,
                    username: session.username,
                    role: session.role,
                    csrf: session.csrf_token,
                    permissions,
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
    // A lost phone: one of the codes saved when two-factor was turned on.
    if let Some(hash) = recovery_digest(code) {
        return Ok(accounts::use_recovery_code(&state.pool, user.id, &hash).await?);
    }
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
    // Its own keys: guessing here must not lock the login page, and the right
    // password must not give back the guesses at the code.
    let key = format!("password:{}", user.username);
    let code_key = format!("code:{}", user.username);
    if !state.auth.logins.try_acquire(&key) {
        return Ok(Err(Denied::Limited));
    }
    let Some(account) = accounts::find_user(&state.pool, user.username.as_str()).await? else {
        return Ok(Err(Denied::Password));
    };
    let password_ok =
        if user.username.as_str() == ROOT_ACCOUNT && account.password_hash == NO_PANEL_PASSWORD {
            root_login_enabled(state).await? && root_password_ok(state, &password).await?
        } else {
            password_matches(state, password, account.password_hash.clone()).await?
        };
    if !password_ok {
        return Ok(Err(Denied::Password));
    }
    state.auth.logins.clear(&key);
    if let Some(code) = code {
        if !state.auth.logins.try_acquire(&code_key) {
            return Ok(Err(Denied::Limited));
        }
        if !second_factor_ok(state, &account, code).await? {
            return Ok(Err(Denied::Code));
        }
        state.auth.logins.clear(&code_key);
    }
    Ok(Ok(account))
}

/// Every refusal looks the same, so nothing tells which part was wrong.
pub(crate) async fn log_in(
    state: &AppState,
    peer: &str,
    credentials: Credentials,
) -> Result<LoginOutcome, AppError> {
    let username = Username::parse(&credentials.username).ok();
    let address = address_key(peer);
    let by_address = format!("address:{address}");
    let by_pair = username
        .as_ref()
        .map(|name| format!("pair:{address}:{name}"));
    let by_user = username.as_ref().map(|name| format!("user:{name}"));
    let logins = &state.auth.logins;
    if !logins.try_acquire(&by_address) {
        return Ok(LoginOutcome::Limited);
    }
    // The strict limit holds for one address at one name. The name alone gets
    // a far higher one, so that a stranger cannot lock its owner out.
    if let Some(key) = &by_pair
        && !logins.try_acquire(key)
    {
        return Ok(LoginOutcome::Limited);
    }
    if let Some(key) = &by_user
        && !logins.try_acquire_shared(key, NAME_LIMIT_TIMES)
    {
        return Ok(LoginOutcome::Limited);
    }

    let mut user = match &username {
        Some(name) => accounts::find_user(&state.pool, name.as_str()).await?,
        None => None,
    };
    let password_ok = if root_attempt(state, username.as_ref(), user.as_ref()).await? {
        let ok = root_password_ok(state, &credentials.password).await?;
        if ok {
            user = root_account(state, user).await?;
        }
        ok
    } else {
        let hash = user.as_ref().map_or_else(
            || state.auth.dummy_hash.clone(),
            |user| user.password_hash.clone(),
        );
        password_matches(state, credentials.password, hash).await?
    };
    let tried = username.as_ref().map_or("?", |name| name.as_str());
    let Some(user) = user.filter(|_| password_ok) else {
        audit::record(state, tried, "login", peer, false).await;
        return Ok(LoginOutcome::Refused);
    };
    if !second_factor_ok(state, &user, &credentials.code).await? {
        audit::record(state, tried, "login", peer, false).await;
        return Ok(LoginOutcome::Refused);
    }

    // Only this attempt is given back: one's own sign-in must not reset the
    // count of guesses at others.
    logins.release(&by_address);
    if let Some(key) = &by_pair {
        logins.clear(key);
    }
    if let Some(key) = &by_user {
        logins.release(key);
    }
    // Refused when the password or the second factor changed meanwhile.
    let token = random_token()?;
    let opened = accounts::create_login_session(
        &state.pool,
        &user,
        &token_digest(&token),
        &random_token()?,
        unix_now(),
        LIFETIME_SECS,
    )
    .await?;
    if !opened {
        return Ok(LoginOutcome::Refused);
    }
    signed_in(state, user.id, user.username.as_str(), peer).await?;
    Ok(LoginOutcome::Success(session_cookie(&token, LIFETIME_SECS)))
}

/// The account made by signing in as root has no password of its own: it may
/// use a passkey only while that sign-in is allowed.
pub(crate) async fn passkey_allowed(
    state: &AppState,
    username: &str,
    password_hash: &str,
) -> Result<bool, AppError> {
    if username == ROOT_ACCOUNT && password_hash == NO_PANEL_PASSWORD {
        return root_login_enabled(state).await;
    }
    Ok(true)
}

/// True while the administrator allows the server's root login here.
pub(crate) async fn root_login_enabled(state: &AppState) -> Result<bool, AppError> {
    Ok(config::setting(&state.pool, ROOT_LOGIN_SETTING)
        .await?
        .as_deref()
        == Some("on"))
}

/// Whether this attempt is the root sign-in: the name is `root`, the option
/// is on, and no panel account of that name kept a password of its own.
async fn root_attempt(
    state: &AppState,
    name: Option<&Username>,
    existing: Option<&User>,
) -> Result<bool, AppError> {
    if name.is_none_or(|name| name.as_str() != ROOT_ACCOUNT) {
        return Ok(false);
    }
    if existing.is_some_and(|user| user.password_hash != NO_PANEL_PASSWORD) {
        return Ok(false);
    }
    root_login_enabled(state).await
}

/// Asks the daemon whether this is the system's root password. Any trouble
/// reaching it counts as no.
async fn root_password_ok(state: &AppState, password: &str) -> Result<bool, AppError> {
    let Ok(password) = RootPassword::parse(password) else {
        return Ok(false);
    };
    let request = DaemonRequest::VerifyRootLogin { password };
    let answer = ipc_client::request(&state.daemon_socket, request, ROOT_CHECK_WAIT).await;
    Ok(matches!(
        answer,
        Some(DaemonResponse::RootLogin { valid: true })
    ))
}

/// The panel account for a verified root sign-in, made on first use. It is
/// an administrator; an account of that name with another role is refused.
async fn root_account(state: &AppState, existing: Option<User>) -> Result<Option<User>, AppError> {
    if let Some(user) = existing {
        let admin = accounts::role_of(&state.pool, user.id).await? == Some(Role::Admin);
        return Ok(admin.then_some(user));
    }
    let Ok(name) = Username::parse(ROOT_ACCOUNT) else {
        return Ok(None);
    };
    match accounts::create_user(&state.pool, &name, NO_PANEL_PASSWORD).await {
        Ok(_) | Err(DbError::Conflict) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(accounts::find_user(&state.pool, ROOT_ACCOUNT).await?)
}

/// Starts a session for an account that has just proved itself, or has just
/// been made, and returns the `Set-Cookie` value.
pub(crate) async fn open_session(
    state: &AppState,
    user_id: i64,
    username: &str,
    peer: &str,
) -> Result<String, AppError> {
    let token = random_token()?;
    accounts::create_session(
        &state.pool,
        user_id,
        &token_digest(&token),
        &random_token()?,
        unix_now(),
        LIFETIME_SECS,
    )
    .await?;
    signed_in(state, user_id, username, peer).await?;
    Ok(session_cookie(&token, LIFETIME_SECS))
}

/// What follows every new session: the record, and for an administrator the
/// address CrowdSec then leaves alone.
async fn signed_in(
    state: &AppState,
    user_id: i64,
    username: &str,
    peer: &str,
) -> Result<(), AppError> {
    audit::record(state, username, "login", peer, true).await;
    let admin = accounts::role_of(&state.pool, user_id).await? == Some(Role::Admin);
    if let Ok(address) = peer.parse()
        && admin
    {
        // Not waited for: signing in does not depend on CrowdSec.
        let socket = state.daemon_socket.clone();
        tokio::spawn(async move {
            let request = DaemonRequest::TrustAddress { address };
            ipc_client::request(&socket, request, ROOT_CHECK_WAIT).await;
        });
    }
    Ok(())
}

/// Returns the `Set-Cookie` value that clears the cookie.
pub(crate) async fn log_out(state: &AppState, user: &CurrentUser) -> Result<String, AppError> {
    accounts::delete_session(&state.pool, &user.token_hash).await?;
    Ok(session_cookie("", 0))
}

/// The administrator who was looking through this account, if one was.
pub(crate) async fn returning_admin(
    state: &AppState,
    user: &CurrentUser,
) -> Result<Option<String>, AppError> {
    let actor = support::actor(&state.pool, &user.token_hash).await?;
    // Only while the session this was opened from still stands: signing out
    // everywhere or changing the password ends that way back too.
    let origin = support::origin(&state.pool, &user.token_hash).await?;
    if accounts::find_session(&state.pool, &origin, unix_now())
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let Some(admin) = accounts::find_user(&state.pool, &actor).await? else {
        return Ok(None);
    };
    if accounts::role_of(&state.pool, admin.id).await? != Some(Role::Admin) {
        return Ok(None);
    }
    let cookie = open_session(state, admin.id, admin.username.as_str(), "return").await?;
    accounts::delete_session(&state.pool, &origin).await?;
    Ok(Some(cookie))
}

/// Says in the page whose account this is; it opens nothing by itself.
pub(crate) fn marker_cookie(name: &str) -> String {
    let age = if name.is_empty() { 0 } else { 60 * 60 };
    format!("acp_as={name}; Path=/; SameSite=Strict; Max-Age={age}")
}

/// A session on an account that somebody else uses: its cookie and the marker.
pub(crate) async fn open_actor_session(
    state: &AppState,
    user_id: i64,
    username: &str,
    actor: &str,
    origin: &str,
    ttl: i64,
) -> Result<[String; 2], AppError> {
    let token = random_token()?;
    let digest = token_digest(&token);
    let csrf = random_token()?;
    accounts::create_session(&state.pool, user_id, &digest, &csrf, unix_now(), ttl).await?;
    support::set_actor(&state.pool, &digest, actor, origin).await?;
    Ok([session_cookie(&token, ttl), marker_cookie(username)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manager_may_download_into_their_site_and_a_viewer_may_not() {
        for path in ["/sites/1/fetch", "/sites/1/fetch/cancel"] {
            let found = manager_target(&Method::POST, path);
            assert!(matches!(found, Target::Site(_, false)), "{path}");
        }
    }
}
