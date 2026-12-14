//! The HTML pages. Forms post and redirect, so they work without scripts;
//! htmx only refreshes status, Alpine only guards the delete buttons, and the
//! file manager and editor are plain scripts.

use std::net::SocketAddr;

use acpalius_core::admin::ServiceAction;
use acpalius_core::db::{self, DbError, accounts, config, panel};
use acpalius_core::models::{Framework, Job, JobStatus, PhpVersion, Site};
use acpalius_core::validation::SiteId;
use askama::Template;
use axum::Router;
use axum::extract::{ConnectInfo, Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;

use crate::audit;
use crate::auth::session::{Credentials, CurrentUser, LoginOutcome, Protected, log_in, log_out};
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::state::AppState;

/// Shown in the footer of every page.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

mod admin;
mod dashboard;
mod files;
mod protection;
mod services;
mod site;

type Page = Result<Response, AppError>;

/// The buttons of the services table, in their order.
pub(crate) fn admin_actions() -> &'static [ServiceAction; 4] {
    &ServiceAction::ALL
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login))
        .route("/logout", post(logout))
        .route("/lang/{code}", get(language))
        .route("/sites", get(sites).post(create_site))
        .merge(dashboard::routes())
        .merge(protection::routes())
        .merge(site::routes())
        .merge(services::routes())
        .merge(files::routes())
        .merge(admin::routes())
}

#[derive(Template)]
#[template(path = "web/login.html")]
struct LoginTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
}

#[derive(Template)]
#[template(path = "web/sites.html")]
struct SitesTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
    sites: Vec<Site>,
    frameworks: &'static [Framework],
    versions: Vec<PhpVersion>,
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
#[template(path = "web/task.html")]
struct TaskTemplate {
    t: &'static Texts,
    site_id: SiteId,
    task: Option<Task>,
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

async fn find_site(state: &AppState, id: &str) -> Result<Option<Site>, AppError> {
    let Some(id) = parse_site_id(id) else {
        return Ok(None);
    };
    match db::get_site(&state.pool, id).await {
        Ok(site) => Ok(Some(site)),
        Err(DbError::NotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The address shown for this server: what the administrator set, else the one
/// it reaches the internet from.
async fn server_ip(state: &AppState) -> Result<String, AppError> {
    let set = config::setting(&state.pool, "server_ip").await?;
    Ok(set
        .or_else(|| state.detected_ip.map(|ip| ip.to_string()))
        .unwrap_or_else(|| "127.0.0.1".to_owned()))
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
        account: String::new(),
        admin: false,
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
        account: String::new(),
        admin: false,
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

async fn sites(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let t = i18n::from_request(&headers);
    let mut listed = panel::list_sites(&state.pool).await?;
    if !user.is_admin() {
        let assigned = accounts::assigned_sites(&state.pool, user.id).await?;
        listed.retain(|site| assigned.contains(&site.id));
    }
    render(&SitesTemplate {
        t,
        account: user.username.as_str().to_owned(),
        admin: user.is_admin(),
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        sites: listed,
        frameworks: Framework::ALL,
        versions: state.installed.php_versions(),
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
        return redirect("/sites?error=invalid");
    };
    match panel::create_site(&state.pool, &site).await {
        Ok((id, _)) => {
            let actor = request.user.username.as_str();
            let domain = site.domain.as_str();
            audit::record(&state, actor, "site.create", domain, true).await;
            redirect(&format!("/sites/{id}"))
        }
        Err(DbError::Conflict) => redirect("/sites?error=exists"),
        Err(error) => Err(error.into()),
    }
}

/// Redirects back to `page` after queueing work, or with why not.
fn after_change(page: &str, result: Result<(), DbError>) -> Page {
    match result {
        Ok(()) => redirect(page),
        Err(DbError::Conflict) => redirect(&format!("{page}?error=exists")),
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}
