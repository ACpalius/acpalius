//! The Security page: two-factor login and API keys.

use acpalius_core::auth::{new_totp_secret, token_digest, totp_url, verify_totp};
use acpalius_core::db::DbError;
use acpalius_core::db::accounts::{self, ApiKey, User};
use acpalius_core::models::ApiScope;
use acpalius_core::validation::Label;
use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Deserialize;

use super::{Nothing, Page, PageQuery, redirect, render};
use crate::auth::api_key::new_token;
use crate::auth::session::{CurrentUser, Denied, Protected, reauthenticate};
use crate::auth::unix_now;
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::installed::Installed;
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/security", get(security_page))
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

#[derive(Template)]
#[template(path = "web/security.html")]
struct SecurityTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    installed: Installed,
    two_factor: bool,
    enrolment: Option<Enrolment>,
    keys: Vec<ApiKey>,
    token: Option<String>,
}

/// What differs from the plain page.
#[derive(Default)]
struct View {
    error: Option<&'static str>,
    enrolment: Option<Enrolment>,
    token: Option<String>,
}

async fn account(state: &AppState, user: &CurrentUser) -> Result<User, AppError> {
    accounts::find_user(&state.pool, user.username.as_str())
        .await?
        .ok_or_else(|| DbError::NotFound.into())
}

async fn show(state: &AppState, headers: &HeaderMap, user: CurrentUser, view: View) -> Page {
    let two_factor = account(state, &user).await?.totp_secret.is_some();
    render(&SecurityTemplate {
        t: i18n::from_request(headers),
        csrf: Some(user.csrf),
        error: view.error,
        installed: state.installed,
        two_factor,
        enrolment: view.enrolment,
        keys: accounts::list_api_keys(&state.pool).await?,
        token: view.token,
    })
}

async fn security_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let view = View {
        error: i18n::from_request(&headers).error(&query.error),
        ..View::default()
    };
    show(&state, &headers, user, view).await
}

fn denied(reason: &Denied) -> Page {
    redirect(match reason {
        Denied::Password => "/security?error=password",
        Denied::Code => "/security?error=code",
        Denied::Limited => "/security?error=limited",
    })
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
        Err(reason) => return denied(&reason),
    };
    // Replacing a secret that is in use goes through "turn off" first.
    if account.totp_secret.is_some() {
        return redirect("/security");
    }
    let secret = new_totp_secret()?;
    accounts::set_pending_totp(&state.pool, account.id, &secret).await?;
    let view = View {
        enrolment: Some(Enrolment::new(&secret, account.username.as_str())?),
        ..View::default()
    };
    show(&state, &headers, user, view).await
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
        return redirect("/security");
    };
    let now = u64::try_from(unix_now()).unwrap_or(0);
    let Some(step) = verify_totp(&secret, &request.form.code, now) else {
        let view = View {
            error: Some(i18n::from_request(&headers).error_code),
            enrolment: Some(Enrolment::new(&secret, account.username.as_str())?),
            ..View::default()
        };
        return show(&state, &headers, user, view).await;
    };
    accounts::enable_totp(&state.pool, account.id, step, user.token_hash()).await?;
    tracing::info!(user = %user.username, "two-factor login turned on");
    redirect("/security")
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
        Err(reason) => return denied(&reason),
    };
    accounts::disable_totp(&state.pool, account.id).await?;
    tracing::info!(user = %user.username, "two-factor login turned off");
    redirect("/security")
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
        return redirect("/security?error=invalid");
    };
    let token = new_token()?;
    match accounts::create_api_key(&state.pool, &name, &token_digest(&token), scope, &ips).await {
        Ok(_) => {}
        Err(DbError::Conflict) => return redirect("/security?error=exists"),
        Err(error) => return Err(error.into()),
    }
    tracing::info!(user = %request.user.username, api_key = %name, "API key created");
    let view = View {
        token: Some(token),
        ..View::default()
    };
    show(&state, &headers, request.user, view).await
}

async fn delete_api_key(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    _request: Protected<Nothing>,
) -> Page {
    match accounts::delete_api_key(&state.pool, id).await {
        Ok(()) | Err(DbError::NotFound) => redirect("/security"),
        Err(error) => Err(error.into()),
    }
}
