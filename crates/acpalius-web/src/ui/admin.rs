//! The Admin Area: what concerns the whole server rather than one site.
//! Accounts, API keys, two-factor login, settings and all databases.

use std::net::IpAddr;

use acpalius_core::auth::{new_totp_secret, token_digest, totp_url, verify_totp};
use acpalius_core::db::accounts::{self, Account, ApiKey, User};
use acpalius_core::db::services::{self as store, Database};
use acpalius_core::db::{DbError, config, panel};
use acpalius_core::models::ApiScope;
use acpalius_core::validation::{Label, SiteId, Username};
use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Redirect;
use axum::routing::{get, post};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Deserialize;

use super::{Nothing, Page, PageQuery, not_found, redirect, render};
use crate::auth::api_key::new_token;
use crate::auth::session::{CurrentUser, Denied, Protected, hash_new_password, reauthenticate};
use crate::auth::unix_now;
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::installed::Installed;
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin", get(|| async { Redirect::to("/admin/users") }))
        .route("/admin/users", get(users_page).post(create_user))
        .route("/admin/users/password", post(change_password))
        .route("/admin/users/{id}/delete", post(delete_user))
        .route("/admin/api-keys", get(api_keys_page))
        .route("/admin/security", get(security_page))
        .route("/admin/settings", get(settings_page).post(save_settings))
        .route("/admin/databases", get(databases_page))
        .route("/security/2fa/start", post(start))
        .route("/security/2fa/confirm", post(confirm))
        .route("/security/2fa/disable", post(disable))
        .route("/api-keys", post(create_api_key))
        .route("/api-keys/{id}/delete", post(delete_api_key))
}

/// A secret on its way into the user's authenticator app.
struct Enrolment {
    secret: String,
    url: String,
    /// Inline SVG made here from the URL, never from user input as markup.
    qr: String,
}

impl Enrolment {
    fn new(secret: &str, account: &str) -> Result<Self, AppError> {
        let url = totp_url(secret, account)?;
        let image = QrCode::new(url.as_bytes())?
            .render::<svg::Color>()
            .min_dimensions(200, 200)
            .build();
        // The XML declaration has no place inside an HTML page.
        let qr = image
            .find("<svg")
            .map_or_else(String::new, |start| image[start..].to_owned());
        Ok(Self {
            secret: secret.to_owned(),
            url,
            qr,
        })
    }
}

/// What every page of the area has.
struct Frame {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    error: Option<&'static str>,
    installed: Installed,
}

impl Frame {
    fn new(state: &AppState, headers: &HeaderMap, user: CurrentUser, error: &str) -> Self {
        let t = i18n::from_request(headers);
        Self {
            t,
            account: user.username.as_str().to_owned(),
            csrf: Some(user.csrf),
            error: t.error(error),
            installed: state.installed,
        }
    }
}

// Askama reads fields of the template itself, so each page repeats the frame.
macro_rules! page {
    ($template:literal $name:ident { $($field:ident: $type:ty),* }) => {
        #[derive(Template)]
        #[template(path = $template)]
        struct $name {
            t: &'static Texts,
            csrf: Option<String>,
            account: String,
            error: Option<&'static str>,
            installed: Installed,
            section: &'static str,
            $($field: $type),*
        }

        impl $name {
            fn of(frame: Frame, section: &'static str, $($field: $type),*) -> Self {
                Self {
                    t: frame.t,
                    csrf: frame.csrf,
                    account: frame.account,
                    error: frame.error,
                    installed: frame.installed,
                    section,
                    $($field),*
                }
            }
        }
    };
}

page!("web/admin/users.html" UsersTemplate { users: Vec<Account> });
page!("web/admin/api_keys.html" ApiKeysTemplate { keys: Vec<ApiKey>, token: Option<String> });
page!("web/admin/security.html" SecurityTemplate { two_factor: bool, enrolment: Option<Enrolment> });
page!("web/admin/settings.html" SettingsTemplate { server_ip: String, detected_ip: String });
page!("web/admin/databases.html" DatabasesTemplate { databases: Vec<Listed> });

struct Listed {
    site_id: SiteId,
    domain: String,
    database: Database,
}

async fn account(state: &AppState, user: &CurrentUser) -> Result<User, AppError> {
    accounts::find_user(&state.pool, user.username.as_str())
        .await?
        .ok_or_else(|| DbError::NotFound.into())
}

/// Back to `page` with why the login of the person was not accepted.
fn denied(page: &str, reason: &Denied) -> Page {
    let code = match reason {
        Denied::Password => "password",
        Denied::Code => "code",
        Denied::Limited => "limited",
    };
    redirect(&format!("{page}?error={code}"))
}

async fn users_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let users = accounts::list_users(&state.pool).await?;
    let frame = Frame::new(&state, &headers, user, &query.error);
    render(&UsersTemplate::of(frame, "users", users))
}

#[derive(Deserialize)]
struct NewUserForm {
    username: String,
    new_password: String,
    /// The administrator's own.
    password: String,
    #[serde(default)]
    code: String,
}

async fn create_user(State(state): State<AppState>, request: Protected<NewUserForm>) -> Page {
    let (user, form) = (request.user, request.form);
    let Ok(username) = Username::parse(form.username.trim()) else {
        return redirect("/admin/users?error=invalid");
    };
    if let Err(reason) = reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        return denied("/admin/users", &reason);
    }
    let Some(hash) = hash_new_password(&state, form.new_password).await? else {
        return redirect("/admin/users?error=password_length");
    };
    match accounts::create_user(&state.pool, &username, &hash).await {
        Ok(_) => {
            tracing::info!(user = %user.username, account = %username, "administrator added");
            redirect("/admin/users")
        }
        Err(DbError::Conflict) => redirect("/admin/users?error=exists"),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
struct ProofForm {
    password: String,
    #[serde(default)]
    code: String,
}

async fn delete_user(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<ProofForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let own = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(own) => own,
        Err(reason) => return denied("/admin/users", &reason),
    };
    if own.id == id {
        return redirect("/admin/users?error=self");
    }
    match accounts::delete_user(&state.pool, id).await {
        Ok(()) => {
            tracing::info!(user = %user.username, account_id = id, "administrator removed");
            redirect("/admin/users")
        }
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Conflict) => redirect("/admin/users?error=self"),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
struct PasswordChangeForm {
    password: String,
    #[serde(default)]
    code: String,
    new_password: String,
    repeat: String,
}

async fn change_password(
    State(state): State<AppState>,
    request: Protected<PasswordChangeForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    if form.new_password != form.repeat {
        return redirect("/admin/users?error=repeat");
    }
    let own = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(own) => own,
        Err(reason) => return denied("/admin/users", &reason),
    };
    let Some(hash) = hash_new_password(&state, form.new_password).await? else {
        return redirect("/admin/users?error=password_length");
    };
    accounts::set_password(&state.pool, own.id, &hash, user.token_hash()).await?;
    tracing::info!(user = %user.username, "password changed");
    redirect("/admin/users")
}

async fn show_api_keys(state: &AppState, frame: Frame, token: Option<String>) -> Page {
    let keys = accounts::list_api_keys(&state.pool).await?;
    render(&ApiKeysTemplate::of(frame, "api-keys", keys, token))
}

async fn api_keys_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let frame = Frame::new(&state, &headers, user, &query.error);
    show_api_keys(&state, frame, None).await
}

#[derive(Deserialize)]
struct ApiKeyForm {
    name: String,
    scope: String,
    #[serde(default)]
    allowed_ips: String,
}

async fn create_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<ApiKeyForm>,
) -> Page {
    let form = request.form;
    let (Ok(name), Ok(scope), Ok(ips)) = (
        Label::parse(&form.name),
        ApiScope::parse(&form.scope),
        forms::address_list(&form.allowed_ips),
    ) else {
        return redirect("/admin/api-keys?error=invalid");
    };
    let token = new_token()?;
    match accounts::create_api_key(&state.pool, &name, &token_digest(&token), scope, &ips).await {
        Ok(_) => {}
        Err(DbError::Conflict) => return redirect("/admin/api-keys?error=exists"),
        Err(error) => return Err(error.into()),
    }
    tracing::info!(user = %request.user.username, api_key = %name, "API key created");
    let frame = Frame::new(&state, &headers, request.user, "");
    show_api_keys(&state, frame, Some(token)).await
}

async fn delete_api_key(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    _request: Protected<Nothing>,
) -> Page {
    match accounts::delete_api_key(&state.pool, id).await {
        Ok(()) | Err(DbError::NotFound) => redirect("/admin/api-keys"),
        Err(error) => Err(error.into()),
    }
}

async fn show_security(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    error: &str,
    enrolment: Option<Enrolment>,
) -> Page {
    let two_factor = account(state, &user).await?.totp_secret.is_some();
    let frame = Frame::new(state, headers, user, error);
    render(&SecurityTemplate::of(
        frame, "security", two_factor, enrolment,
    ))
}

async fn security_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    show_security(&state, &headers, user, &query.error, None).await
}

#[derive(Deserialize)]
struct PasswordForm {
    password: String,
}

async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<PasswordForm>,
) -> Page {
    let user = request.user;
    let account = match reauthenticate(&state, &user, request.form.password, None).await? {
        Ok(account) => account,
        Err(reason) => return denied("/admin/security", &reason),
    };
    // Replacing a secret that is in use goes through "turn off" first.
    if account.totp_secret.is_some() {
        return redirect("/admin/security");
    }
    let secret = new_totp_secret()?;
    accounts::set_pending_totp(&state.pool, account.id, &secret).await?;
    let enrolment = Enrolment::new(&secret, account.username.as_str())?;
    show_security(&state, &headers, user, "", Some(enrolment)).await
}

#[derive(Deserialize)]
struct CodeForm {
    code: String,
}

async fn confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<CodeForm>,
) -> Page {
    let user = request.user;
    let account = account(&state, &user).await?;
    let Some(secret) = account.totp_pending else {
        return redirect("/admin/security");
    };
    let now = u64::try_from(unix_now()).unwrap_or(0);
    let Some(step) = verify_totp(&secret, &request.form.code, now) else {
        let enrolment = Enrolment::new(&secret, account.username.as_str())?;
        return show_security(&state, &headers, user, "code", Some(enrolment)).await;
    };
    accounts::enable_totp(&state.pool, account.id, step, user.token_hash()).await?;
    tracing::info!(user = %user.username, "two-factor login turned on");
    redirect("/admin/security")
}

#[derive(Deserialize)]
struct DisableForm {
    password: String,
    code: String,
}

async fn disable(State(state): State<AppState>, request: Protected<DisableForm>) -> Page {
    let user = request.user;
    let form = request.form;
    let account = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(account) => account,
        Err(reason) => return denied("/admin/security", &reason),
    };
    accounts::disable_totp(&state.pool, account.id).await?;
    tracing::info!(user = %user.username, "two-factor login turned off");
    redirect("/admin/security")
}

async fn settings_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let set = config::setting(&state.pool, "server_ip").await?;
    let detected = state.detected_ip.map(|ip| ip.to_string());
    let frame = Frame::new(&state, &headers, user, &query.error);
    render(&SettingsTemplate::of(
        frame,
        "settings",
        set.unwrap_or_default(),
        detected.unwrap_or_default(),
    ))
}

#[derive(Deserialize)]
struct SettingsForm {
    #[serde(default)]
    server_ip: String,
}

async fn save_settings(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let text = request.form.server_ip.trim();
    // Stored in the parsed form; empty goes back to the detected address.
    let value = match text.parse::<IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) if text.is_empty() => String::new(),
        Err(_) => return redirect("/admin/settings?error=invalid"),
    };
    config::set_setting(&state.pool, "server_ip", &value).await?;
    tracing::info!(user = %request.user.username, "server address changed");
    redirect("/admin/settings")
}

async fn databases_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Page {
    let mut databases = Vec::new();
    for site in panel::list_sites(&state.pool).await? {
        for database in store::list_databases(&state.pool, site.id).await? {
            databases.push(Listed {
                site_id: site.id,
                domain: site.domain.as_str().to_owned(),
                database,
            });
        }
    }
    let frame = Frame::new(&state, &headers, user, "");
    render(&DatabasesTemplate::of(frame, "databases", databases))
}
