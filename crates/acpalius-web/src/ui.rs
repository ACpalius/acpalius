//! The HTML pages. Forms post and redirect, so they work without scripts;
//! htmx only refreshes status, Alpine only guards the delete button.

use std::net::SocketAddr;

use acpalius_core::auth::token_digest;
use acpalius_core::db::accounts::{self, ApiKey};
use acpalius_core::db::panel::{self, SshKey};
use acpalius_core::db::{self, DbError};
use acpalius_core::models::{ApiScope, Framework, Job, JobKind, JobStatus, PhpVersion, Site};
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{Label, SiteId};
use askama::Template;
use axum::Router;
use axum::extract::{ConnectInfo, Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;

use crate::auth::api_key::new_token;
use crate::auth::session::{Credentials, CurrentUser, LoginOutcome, Protected, log_in, log_out};
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::ipc_client;
use crate::state::AppState;

type Page = Result<Response, AppError>;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login))
        .route("/logout", post(logout))
        .route("/lang/{code}", get(language))
        .route("/", get(dashboard))
        .route("/daemon", get(daemon))
        .route("/sites", post(create_site))
        .route("/sites/{id}", get(site_page))
        .route("/sites/{id}/status", get(site_status))
        .route("/sites/{id}/retry", post(retry))
        .route("/sites/{id}/delete", post(delete_site))
        .route("/sites/{id}/ssh-keys", post(add_key))
        .route("/sites/{id}/ssh-keys/{key_id}/delete", post(remove_key))
        .route("/api-keys", get(api_keys_page).post(create_api_key))
        .route("/api-keys/{id}/delete", post(delete_api_key))
}

#[derive(Template)]
#[template(path = "web/login.html")]
struct LoginTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
}

#[derive(Template)]
#[template(path = "web/dashboard.html")]
struct DashboardTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    sites: Vec<Site>,
    frameworks: &'static [Framework],
    php_versions: &'static [PhpVersion],
}

/// The latest task of a site, refreshed by htmx while it is open.
struct Task {
    job: Job,
    open: bool,
}

impl From<Job> for Task {
    fn from(job: Job) -> Self {
        let open = matches!(job.status, JobStatus::Pending | JobStatus::Running);
        Self { job, open }
    }
}

#[derive(Template)]
#[template(path = "web/site.html")]
struct SiteTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    site: Site,
    user: String,
    task: Option<Task>,
    keys: Vec<SshKey>,
}

#[derive(Template)]
#[template(path = "web/task.html")]
struct TaskTemplate {
    t: &'static Texts,
    site_id: SiteId,
    task: Option<Task>,
}

#[derive(Template)]
#[template(path = "web/api_keys.html")]
struct ApiKeysTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    keys: Vec<ApiKey>,
    token: Option<String>,
}

#[derive(Template)]
#[template(path = "web/daemon.html")]
struct DaemonTemplate {
    t: &'static Texts,
    version: Option<String>,
}

fn render(template: &impl Template) -> Page {
    Ok(Html(template.render()?).into_response())
}

fn redirect(to: &str) -> Page {
    Ok(Redirect::to(to).into_response())
}

fn not_found() -> Page {
    Ok(StatusCode::NOT_FOUND.into_response())
}

fn parse_site_id(raw: &str) -> Option<SiteId> {
    raw.parse().ok().and_then(|id| SiteId::new(id).ok())
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default)]
    error: String,
}

async fn login_page(headers: HeaderMap) -> Page {
    render(&LoginTemplate {
        t: i18n::from_request(&headers),
        csrf: None,
        error: None,
    })
}

async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(credentials): Form<Credentials>,
) -> Page {
    let t = i18n::from_request(&headers);
    let outcome = log_in(&state, &peer.ip().to_string(), credentials).await?;
    let (status, error) = match outcome {
        LoginOutcome::Success(cookie) => {
            return Ok(([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response());
        }
        LoginOutcome::Refused => (StatusCode::UNAUTHORIZED, t.login_failed),
        LoginOutcome::Limited => (StatusCode::TOO_MANY_REQUESTS, t.login_limited),
    };
    let page = LoginTemplate {
        t,
        csrf: None,
        error: Some(error),
    };
    Ok((status, Html(page.render()?)).into_response())
}

#[derive(Deserialize)]
struct Nothing {}

async fn logout(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    let cookie = log_out(&state, &request.user).await?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response())
}

async fn language(Path(code): Path<String>) -> Response {
    if !matches!(code.as_str(), "tr" | "en") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let cookie = format!("acp_lang={code}; Path=/; SameSite=Lax; Max-Age=31536000");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
}

async fn dashboard(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let t = i18n::from_request(&headers);
    render(&DashboardTemplate {
        t,
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        sites: panel::list_sites(&state.pool).await?,
        frameworks: Framework::ALL,
        php_versions: PhpVersion::ALL,
    })
}

async fn daemon(_: CurrentUser, State(state): State<AppState>, headers: HeaderMap) -> Page {
    render(&DaemonTemplate {
        t: i18n::from_request(&headers),
        version: ipc_client::ping(&state.daemon_socket).await,
    })
}

#[derive(Deserialize)]
struct SiteForm {
    domain: String,
    framework: String,
    php_version: String,
    memory_limit_mb: String,
    cpu_quota_pct: String,
}

async fn create_site(State(state): State<AppState>, request: Protected<SiteForm>) -> Page {
    let form = request.form;
    // Unparsable numbers become 0, which the limits reject.
    let number = |text: &str| text.trim().parse().unwrap_or(0);
    let Ok(site) = forms::new_site(
        &form.domain.trim().to_ascii_lowercase(),
        &form.framework,
        &form.php_version,
        number(&form.memory_limit_mb),
        number(&form.cpu_quota_pct),
    ) else {
        return redirect("/?error=invalid");
    };
    match panel::create_site(&state.pool, &site).await {
        Ok((id, _)) => {
            tracing::info!(user = %request.user.username, site_id = %id, "site requested");
            redirect(&format!("/sites/{id}"))
        }
        Err(DbError::Conflict) => redirect("/?error=exists"),
        Err(error) => Err(error.into()),
    }
}

async fn site_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let site = match db::get_site(&state.pool, id).await {
        Ok(site) => site,
        Err(DbError::NotFound) => return not_found(),
        Err(error) => return Err(error.into()),
    };
    let t = i18n::from_request(&headers);
    render(&SiteTemplate {
        t,
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        user: id.user_name(),
        task: panel::latest_job_for_site(&state.pool, id)
            .await?
            .map(Task::from),
        keys: panel::list_ssh_keys(&state.pool, id).await?,
        site,
    })
}

async fn site_status(
    _: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let Some(task) = panel::latest_job_for_site(&state.pool, id)
        .await?
        .map(Task::from)
    else {
        return not_found();
    };
    let finished = !task.open;
    let mut response = render(&TaskTemplate {
        t: i18n::from_request(&headers),
        site_id: id,
        task: Some(task),
    })?;
    if finished {
        // The whole page changes once the work is over: status, buttons.
        response
            .headers_mut()
            .insert("hx-refresh", axum::http::HeaderValue::from_static("true"));
    }
    Ok(response)
}

/// Redirects back to the site page after queueing work, or with why not.
fn after_change(id: SiteId, result: Result<(), DbError>) -> Page {
    match result {
        Ok(()) => redirect(&format!("/sites/{id}")),
        Err(DbError::Conflict) => redirect(&format!("/sites/{id}?error=exists")),
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}

async fn retry(
    State(state): State<AppState>,
    Path(id): Path<String>,
    _request: Protected<Nothing>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let result = panel::request_site_job(&state.pool, id, JobKind::ProvisionSite).await;
    after_change(id, result.map(drop))
}

#[derive(Deserialize)]
struct DeleteForm {
    #[serde(default)]
    confirm: String,
}

async fn delete_site(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<DeleteForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let site = match db::get_site(&state.pool, id).await {
        Ok(site) => site,
        Err(DbError::NotFound) => return not_found(),
        Err(error) => return Err(error.into()),
    };
    if request.form.confirm.trim() != site.domain.as_str() {
        return redirect(&format!("/sites/{id}?error=confirm"));
    }
    tracing::info!(user = %request.user.username, site_id = %id, "site deletion requested");
    let result = panel::request_site_job(&state.pool, id, JobKind::DeleteSite).await;
    after_change(id, result.map(drop))
}

#[derive(Deserialize)]
struct KeyForm {
    name: String,
    public_key: String,
}

async fn add_key(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<KeyForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(name) = Label::parse(&request.form.name) else {
        return redirect(&format!("/sites/{id}?error=invalid"));
    };
    let Ok(key) = SshPublicKey::parse(&request.form.public_key) else {
        return redirect(&format!("/sites/{id}?error=invalid_key"));
    };
    let result = panel::add_ssh_key(&state.pool, id, &name, &key).await;
    after_change(id, result.map(drop))
}

async fn remove_key(
    State(state): State<AppState>,
    Path((id, key_id)): Path<(String, i64)>,
    _request: Protected<Nothing>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let result = panel::delete_ssh_key(&state.pool, id, key_id).await;
    after_change(id, result.map(drop))
}

async fn api_keys_view(
    state: &AppState,
    t: &'static Texts,
    csrf: String,
    error: Option<&'static str>,
    token: Option<String>,
) -> Page {
    render(&ApiKeysTemplate {
        t,
        csrf: Some(csrf),
        error,
        keys: accounts::list_api_keys(&state.pool).await?,
        token,
    })
}

async fn api_keys_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let t = i18n::from_request(&headers);
    api_keys_view(&state, t, user.csrf, t.error(&query.error), None).await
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
        return redirect("/api-keys?error=invalid");
    };
    let token = new_token()?;
    match accounts::create_api_key(&state.pool, &name, &token_digest(&token), scope, &ips).await {
        Ok(_) => {}
        Err(DbError::Conflict) => return redirect("/api-keys?error=exists"),
        Err(error) => return Err(error.into()),
    }
    tracing::info!(user = %request.user.username, api_key = %name, "API key created");
    let t = i18n::from_request(&headers);
    api_keys_view(&state, t, request.user.csrf, None, Some(token)).await
}

async fn delete_api_key(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    _request: Protected<Nothing>,
) -> Page {
    match accounts::delete_api_key(&state.pool, id).await {
        Ok(()) | Err(DbError::NotFound) => redirect("/api-keys"),
        Err(error) => Err(error.into()),
    }
}
