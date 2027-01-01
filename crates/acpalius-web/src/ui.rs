//! The HTML pages. Forms post and redirect, so they work without scripts;
//! htmx only refreshes status, Alpine only guards the delete buttons, and the
//! file manager and editor are plain scripts.

use std::net::SocketAddr;

use crate::auth::limit::address_key;
use acpalius_core::admin::{PANEL_DOMAIN_SETTING, ServiceAction};
use acpalius_core::db::accounts::Account;
use acpalius_core::db::{self, DbError, accounts, config, panel};
use acpalius_core::models::{
    CageLimits, Framework, Job, JobStatus, PhpVersion, Role, Site, SiteKind,
};
use acpalius_core::validation::{SiteId, SiteUser};
use askama::Template;
use axum::Extension;
use axum::Router;
use axum::extract::{ConnectInfo, Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{AppendHeaders, Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;

use crate::audit;
use crate::auth::session::{
    Credentials, CurrentUser, LoginOutcome, Protected, log_in, log_out, marker_cookie,
    returning_admin,
};
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::state::AppState;
use acpalius_core::apps::App;

/// Shown in the footer of every page.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

static NEWER_RELEASE: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

/// The release the panel could move to, as last asked.
pub(crate) fn newer_release() -> Option<String> {
    NEWER_RELEASE.read().ok().and_then(|newer| newer.clone())
}

pub(crate) fn set_newer_release(latest: Option<String>) {
    if let Ok(mut newer) = NEWER_RELEASE.write() {
        *newer = latest;
    }
}

/// Asks now and then, so the sidebar can say that an update is waiting.
pub async fn watch_releases(state: AppState) {
    use acpalius_core::admin::UpdateAction;
    use acpalius_core::ipc::{DaemonRequest, DaemonResponse};

    loop {
        let request = DaemonRequest::Update {
            action: UpdateAction::Check,
        };
        let wait = std::time::Duration::from_secs(45);
        let reply = crate::ipc_client::request(&state.daemon_socket, request, wait).await;
        let asked = matches!(&reply, Some(DaemonResponse::Update { info }) if info.checked);
        if let Some(DaemonResponse::Update { info }) = reply
            && info.checked
        {
            set_newer_release(info.latest);
        }
        let hours = if asked { 6 } else { 1 };
        tokio::time::sleep(std::time::Duration::from_secs(hours * 3600)).await;
    }
}

mod admin;
mod apps;
mod backups;
mod cron;
mod dashboard;
mod dns;
mod fetch;
mod files;
mod ftp;
pub(crate) mod health;
mod logs;
mod malware;
mod passkeys;
mod pointing;
mod protection;
mod search;
mod services;
mod setup;
mod site;
mod ssl;
mod styleguide;
mod support;
mod vhost_rules;
mod wordpress;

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
        .merge(setup::routes())
        .merge(passkeys::routes())
        .merge(support::routes())
        .merge(dashboard::routes())
        .merge(protection::routes())
        .merge(vhost_rules::routes())
        .merge(site::routes())
        .merge(services::routes())
        .merge(files::routes())
        .merge(fetch::routes())
        .merge(ssl::routes())
        .merge(dns::routes())
        .merge(cron::routes())
        .merge(backups::routes())
        .merge(malware::routes())
        .merge(search::routes())
        .merge(ftp::routes())
        .merge(wordpress::routes())
        .merge(logs::routes())
        .merge(admin::routes())
        .merge(styleguide::routes())
}

#[derive(Template)]
#[template(path = "web/login.html")]
struct LoginTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
    /// For a sign-in with a passkey.
    challenge: String,
}

/// The counts shown in cards above the dashboard and the list of sites.
pub(super) struct Totals {
    pub sites: usize,
    /// Only an administrator is told how many accounts there are.
    pub users: Option<usize>,
    pub subdomains: usize,
}

impl Totals {
    pub(super) fn of<'a>(sites: impl IntoIterator<Item = &'a Site>, users: Option<usize>) -> Self {
        let (mut count, mut subdomains) = (0, 0);
        for site in sites {
            count += 1;
            subdomains += usize::from(site.domain.is_subdomain());
        }
        Self {
            sites: count,
            users,
            subdomains,
        }
    }
}

#[derive(Template)]
#[template(path = "web/sites.html")]
struct SitesTemplate {
    /// A manager's own counts; an administrator has them on the dashboard.
    totals: Option<Totals>,
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
    sites: Vec<SiteListRow>,
    managers: Vec<Account>,
    profiles: Vec<ProfileChoice>,
    frameworks: &'static [Framework],
    versions: Vec<PhpVersion>,
}

/// An isolation profile as the "Add site" form offers it.
pub(crate) struct ProfileChoice {
    pub id: i64,
    pub name: String,
}

pub(crate) async fn profile_choices(
    pool: &sqlx::SqlitePool,
) -> Result<Vec<ProfileChoice>, DbError> {
    Ok(acpalius_core::db::isolation::profiles(pool)
        .await?
        .into_iter()
        .map(|profile| ProfileChoice {
            id: profile.id,
            name: profile.name.as_str().to_owned(),
        })
        .collect())
}

struct SiteListRow {
    site: Site,
    assigned_users: Vec<String>,
    filter_users: String,
}

/// The latest task of a site, refreshed by htmx while it is open.
struct Task {
    job: Job,
    open: bool,
    /// The page came from a form that showed something once (a password):
    /// it must not reload itself when the task is done.
    keep: bool,
}

impl Task {
    /// Running, waiting or failed: what a person should still look at.
    fn needs_attention(&self) -> bool {
        self.open || self.job.status == JobStatus::Failed
    }
}

impl From<Job> for Task {
    fn from(job: Job) -> Self {
        let open = matches!(job.status, JobStatus::Pending | JobStatus::Running);
        Self {
            job,
            open,
            keep: false,
        }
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

/// A page that is not there: a short answer in both languages with a way back,
/// not an empty body.
const NOT_FOUND_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>404 · ACpalius</title><link rel=\"stylesheet\" href=\"/assets/base.css\"></head><body><main class=\"app-container\"><h1>404</h1><p>This page does not exist, or you may not see it. · Bu sayfa yok ya da görme yetkiniz yok.</p><p><a href=\"/\">ACpalius · Ana sayfa</a> · <a href=\"/sites\">Sites · Siteler</a></p></main></body></html>";

fn missing() -> Response {
    (StatusCode::NOT_FOUND, Html(NOT_FOUND_PAGE)).into_response()
}

/// What any address nobody serves answers.
pub(crate) async fn fallback() -> Response {
    missing()
}

fn not_found() -> Page {
    Ok(missing())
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

/// The addresses of this server as people typed them, one per line or
/// separated by commas or blanks. `None` when any of them is not an address a
/// visitor could use.
pub(crate) fn parse_addresses(text: &str) -> Option<Vec<std::net::IpAddr>> {
    let mut found: Vec<std::net::IpAddr> = Vec::new();
    for token in text
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|token| !token.is_empty())
    {
        let address: std::net::IpAddr = token.parse().ok()?;
        if address.is_loopback() || address.is_unspecified() || address.is_multicast() {
            return None;
        }
        if !found.contains(&address) {
            found.push(address);
        }
    }
    (found.len() <= 16).then_some(found)
}

/// The addresses shown for this server, IPv4 first: what the administrator
/// set, else the ones it reaches the internet from.
async fn server_ips(state: &AppState) -> Result<Vec<String>, AppError> {
    let set = config::setting(&state.pool, "server_ip").await?;
    let mut found = set
        .as_deref()
        .and_then(parse_addresses)
        .filter(|list| !list.is_empty())
        .unwrap_or_else(|| state.detected_ips.clone());
    found.sort_by_key(std::net::IpAddr::is_ipv6);
    let list: Vec<String> = found.iter().map(ToString::to_string).collect();
    Ok(if list.is_empty() {
        vec!["127.0.0.1".to_owned()]
    } else {
        list
    })
}

/// Where the database manager answers and which program it is.
pub(crate) struct ManagerLink {
    base: String,
    pub tool: acpalius_core::admin::DbTool,
}

impl ManagerLink {
    /// The address of the manager itself.
    pub fn base(&self) -> &str {
        &self.base
    }
    /// Whether the program can open a database of this engine: phpMyAdmin
    /// does not know PostgreSQL.
    pub fn opens(&self, engine: &str) -> bool {
        !(self.tool == acpalius_core::admin::DbTool::PhpMyAdmin && engine == "postgresql")
    }

    /// The manager's page that uses a one-time sign-in. The token is of a
    /// checked alphabet (32 hex digits), so it carries nothing into the link.
    pub fn sign_in(&self, token: &str) -> String {
        format!("{}/acp-login.php?t={token}", self.base)
    }
}

/// The chosen program, on or off.
async fn manager_tool(state: &AppState) -> Result<acpalius_core::admin::DbTool, AppError> {
    Ok(
        config::setting(&state.pool, acpalius_core::admin::DB_MANAGER_TOOL_SETTING)
            .await?
            .and_then(|name| acpalius_core::admin::DbTool::parse(&name))
            .unwrap_or(acpalius_core::admin::DbTool::Adminer),
    )
}

/// Where the database manager is, when it is on: the name the browser used
/// for the panel, on the manager's own port. Only a plain host name or
/// address from the request is let into the link.
/// `opening`: a button that opens a database also shows while the manager
/// sleeps after standing unused, and to an administrator while it is off.
async fn manager_base(
    state: &AppState,
    headers: &HeaderMap,
    opening: Option<bool>,
) -> Result<Option<ManagerLink>, AppError> {
    let on = config::setting(&state.pool, acpalius_core::admin::DB_MANAGER_SETTING).await?;
    let shown = match (on.as_deref(), opening) {
        (Some("on"), _) | (Some("idle"), Some(_)) => true,
        (_, Some(admin)) => admin,
        _ => false,
    };
    if !shown {
        return Ok(None);
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    // Drop the panel's port; an IPv6 literal keeps its brackets.
    let name = match host.rfind(':') {
        Some(at) if !host[at..].contains(']') => &host[..at],
        _ => host,
    };
    let plain = !name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'));
    let name = if plain {
        name.to_owned()
    } else {
        server_ip(state).await?
    };
    // It is always served over HTTPS, behind the panel's login.
    Ok(Some(ManagerLink {
        base: format!("https://{name}:{}", acpalius_core::admin::DB_MANAGER_PORT),
        tool: manager_tool(state).await?,
    }))
}

/// The first of them, for one-line uses such as the SFTP command.
async fn server_ip(state: &AppState) -> Result<String, AppError> {
    Ok(server_ips(state).await?.swap_remove(0))
}

#[derive(Deserialize)]
struct PageQuery {
    #[serde(default)]
    error: String,
    /// The databases tab: which form is open.
    #[serde(default)]
    add: String,
    #[serde(default)]
    edit: String,
}

async fn login_page(
    State(state): State<AppState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Page {
    // A panel nobody has an account on opens the first-run page instead.
    if !accounts::has_users(&state.pool).await? {
        return redirect("/setup");
    }
    render(&LoginTemplate {
        t: i18n::from_request(&headers),
        csrf: None,
        account: String::new(),
        admin: false,
        error: None,
        challenge: state.auth.challenges.issue(
            &peer.map_or_else(String::new, |peer| address_key(&peer.0.0.ip().to_string())),
        )?,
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
        challenge: state
            .auth
            .challenges
            .issue(&address_key(&peer.ip().to_string()))?,
    };
    Ok((status, Html(page.render()?)).into_response())
}

#[derive(Deserialize)]
struct Nothing {}

async fn logout(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    let admin = returning_admin(&state, &request.user).await?;
    let ended = log_out(&state, &request.user).await?;
    let (cookie, to) = match admin {
        Some(cookie) => (cookie, "/admin/users"),
        None => (ended, "/login"),
    };
    let cookies = AppendHeaders([
        (header::SET_COOKIE, cookie),
        (header::SET_COOKIE, marker_cookie("")),
    ]);
    Ok((cookies, Redirect::to(to)).into_response())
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
    let mut own_sites = Vec::new();
    let managers: Vec<Account> = if user.is_admin() {
        accounts::list_users(&state.pool)
            .await?
            .into_iter()
            .filter(|account| account.role == Role::SiteManager)
            .collect()
    } else {
        let assigned = accounts::assigned_sites(&state.pool, user.id).await?;
        // A role that opens every site lists every site.
        if !user.permissions.views_sites() {
            listed.retain(|site| assigned.contains(&site.id));
        }
        own_sites = assigned;
        Vec::new()
    };
    let totals = (!user.is_admin()).then(|| {
        Totals::of(
            listed.iter().filter(|site| own_sites.contains(&site.id)),
            None,
        )
    });
    let sites = listed
        .into_iter()
        .map(|site| {
            let assigned_users = if user.is_admin() {
                managers
                    .iter()
                    .filter(|manager| manager.sites.contains(&site.id))
                    .map(|manager| manager.username.as_str().to_owned())
                    .collect()
            } else if own_sites.contains(&site.id) {
                vec![user.username.as_str().to_owned()]
            } else {
                Vec::new()
            };
            let filter_users = assigned_users.join(" ");
            SiteListRow {
                site,
                assigned_users,
                filter_users,
            }
        })
        .collect();
    render(&SitesTemplate {
        totals,
        t,
        account: user.username.as_str().to_owned(),
        admin: user.is_admin(),
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        sites,
        managers,
        profiles: profile_choices(&state.pool).await?,
        frameworks: Framework::ALL,
        versions: state.php_versions().await,
    })
}

#[derive(Deserialize)]
struct SiteForm {
    domain: String,
    /// Empty derives it from the domain.
    #[serde(default)]
    site_user: String,
    /// `php`, `wordpress`, `static` or `proxy`.
    #[serde(default = "default_kind")]
    kind: String,
    /// Where a proxy sends requests.
    #[serde(default)]
    upstream: String,
    #[serde(default = "default_framework")]
    framework: String,
    #[serde(default = "default_php_version")]
    php_version: String,
    /// The limits are the administrator's to choose.
    #[serde(default)]
    memory_limit_mb: String,
    #[serde(default)]
    cpu_quota_pct: String,
    #[serde(default = "default_disk_limit_gb")]
    disk_limit_gb: String,
    #[serde(default = "default_monthly_transfer_gb")]
    monthly_transfer_gb: String,
    #[serde(default)]
    owner_user_id: String,
    /// The isolation profile the site starts with; empty is the owner's default.
    #[serde(default)]
    profile_id: String,
    /// The application's administrator, for the kinds that install one.
    #[serde(default)]
    app_title: String,
    #[serde(default)]
    admin_user: String,
    #[serde(default)]
    admin_email: String,
    #[serde(default)]
    app_password: String,
    #[serde(default)]
    multisite: String,
    /// Ticked in the form: the new site starts with its daily backup on.
    #[serde(default)]
    backup_auto: String,
    /// Ticked in the form: the new site is scanned for malware every day.
    #[serde(default)]
    scan_daily: String,
}

fn default_kind() -> String {
    "php".to_owned()
}

/// A site that is not PHP sends neither; its stored values stay the plain ones.
fn default_framework() -> String {
    "generic".to_owned()
}

fn default_php_version() -> String {
    "8.3".to_owned()
}

fn default_disk_limit_gb() -> String {
    CageLimits::DEFAULT_DISK_GB.to_string()
}

fn default_monthly_transfer_gb() -> String {
    CageLimits::DEFAULT_MONTHLY_TRANSFER_GB.to_string()
}

/// What a site created by a site manager may take.
const MANAGER_MEMORY_MB: u32 = 512;
const MANAGER_CPU_PCT: u32 = 100;

async fn create_site(State(state): State<AppState>, request: Protected<SiteForm>) -> Page {
    let (user, form) = (request.user, request.form);
    let number = |text: &str| text.trim().parse().unwrap_or(0);
    // Limits typed by hand are an administrator's way in for scripts and tests;
    // the form chooses an isolation profile instead.
    let by_hand = user.is_admin()
        && form.profile_id.trim().is_empty()
        && !form.memory_limit_mb.trim().is_empty();
    // Whatever a site manager sends, their sites get the standard limits.
    let limits = if by_hand {
        (
            number(&form.memory_limit_mb),
            number(&form.cpu_quota_pct),
            number(&form.disk_limit_gb),
            number(&form.monthly_transfer_gb),
        )
    } else {
        (
            MANAGER_MEMORY_MB,
            MANAGER_CPU_PCT,
            CageLimits::DEFAULT_DISK_GB,
            CageLimits::DEFAULT_MONTHLY_TRANSFER_GB,
        )
    };
    let Ok(mut site) = forms::new_site_with_limits(
        &form.domain.trim().to_ascii_lowercase(),
        &form.framework,
        &form.php_version,
        limits.0,
        limits.1,
        limits.2,
        limits.3,
    ) else {
        return redirect("/sites?error=invalid");
    };
    // A proxy is a way out of the server: only an administrator opens one.
    if form.kind == "proxy" && !user.is_admin() {
        return redirect("/sites?error=invalid");
    }
    // An application of the store runs on an ordinary PHP site.
    let store_app = App::parse(&form.kind);
    let kind_name = if store_app.is_some() {
        "php"
    } else {
        form.kind.as_str()
    };
    let Ok(kind) = SiteKind::parse(kind_name, Some(&form.upstream)) else {
        return redirect("/sites?error=invalid");
    };
    if store_app.is_some() && !App::runs_on(site.php_version) {
        return redirect("/sites?error=app_php");
    }
    let order = if store_app.is_some() || kind == SiteKind::Wordpress {
        let given = apps::Given {
            title: &form.app_title,
            admin_user: &form.admin_user,
            admin_email: &form.admin_email,
            password: &form.app_password,
            multisite: !form.multisite.is_empty(),
        };
        // A WordPress site may also be added empty, to import into it.
        let empty =
            store_app.is_none() && given.password.is_empty() && given.admin_user.trim().is_empty();
        match apps::Order::parse(&form.kind, &given, site.domain.as_str()) {
            Some(order) => Some(order),
            None if empty => None,
            None => return redirect("/sites?error=invalid"),
        }
    } else {
        None
    };
    // Only PHP sites have a framework.
    if kind != SiteKind::Php {
        site.framework = Framework::Generic;
    }
    site.kind = kind;
    // A PHP site can only take a version that is installed and switched on.
    if site.kind.runs_php() && !state.php_versions().await.contains(&site.php_version) {
        return redirect("/sites?error=invalid");
    }
    if form.site_user.trim().is_empty() {
        site.site_user = panel::free_site_user(&state.pool, &site.domain).await?;
    } else {
        match SiteUser::parse(form.site_user.trim()) {
            // The form's own suggestion may be taken (example.com, example.net).
            Ok(chosen) if chosen == SiteUser::suggest(&site.domain) => {
                site.site_user = panel::free_site_user(&state.pool, &site.domain).await?;
            }
            Ok(chosen) => site.site_user = chosen,
            Err(_) => return redirect("/sites?error=invalid"),
        }
    }
    // The panel's own name is not a site's to take.
    let panel = config::setting(&state.pool, PANEL_DOMAIN_SETTING).await?;
    if panel.as_deref() == Some(site.domain.as_str()) {
        return redirect("/sites?error=exists");
    }
    let owner_user_id = if user.is_admin() {
        if form.owner_user_id.trim().is_empty() {
            None
        } else {
            match form.owner_user_id.trim().parse::<i64>() {
                Ok(id) if id > 0 => Some(id),
                _ => return redirect("/sites?error=invalid"),
            }
        }
    } else {
        Some(user.id)
    };
    // The limits come from a profile: the one an administrator chose, else the
    // account's own, else the first one. A site manager cannot choose.
    let profile = if by_hand {
        None
    } else {
        let chosen = if user.is_admin() && !form.profile_id.trim().is_empty() {
            match form.profile_id.trim().parse::<i64>() {
                Ok(id) => Some(id),
                Err(_) => return redirect("/sites?error=invalid"),
            }
        } else if let Some(owner) = owner_user_id {
            acpalius_core::db::isolation::account(&state.pool, owner)
                .await?
                .profile_id
        } else {
            None
        };
        let profile = match chosen {
            Some(id) => match acpalius_core::db::isolation::profile(&state.pool, id).await {
                Ok(profile) => profile,
                Err(DbError::NotFound) => return redirect("/sites?error=invalid"),
                Err(error) => return Err(error.into()),
            },
            // Neither chosen nor given: the plain "Standard" size, else the first.
            None => {
                let mut all = acpalius_core::db::isolation::profiles(&state.pool).await?;
                let at = all
                    .iter()
                    .position(|profile| profile.name.as_str() == "Standard")
                    .unwrap_or(0);
                if at >= all.len() {
                    return redirect("/sites?error=invalid");
                }
                all.swap_remove(at)
            }
        };
        site.limits = profile.limits;
        Some(profile.id)
    };
    let result = panel::create_site_in_profile(&state.pool, &site, owner_user_id, profile).await;
    match result {
        Ok((id, _)) => {
            let actor = user.username.as_str();
            let domain = site.domain.as_str();
            audit::record(&state, actor, "site.create", domain, true).await;
            if !form.backup_auto.is_empty() {
                let policy = acpalius_core::backup::Policy {
                    enabled: true,
                    ..Default::default()
                };
                if let Err(error) =
                    acpalius_core::db::backup::set_policy(&state.pool, id, &policy).await
                {
                    tracing::warn!(%error, "the automatic backup of the new site was not turned on");
                }
            }
            if !form.scan_daily.is_empty()
                && let Err(error) =
                    acpalius_core::db::malware::set_daily(&state.pool, id, true).await
            {
                tracing::warn!(%error, "the daily scan of the new site was not turned on");
            }
            if let Some(order) = order {
                apps::queue(
                    state.clone(),
                    actor.to_owned(),
                    id,
                    domain.to_owned(),
                    order,
                );
            }
            redirect(&format!("/sites/{id}"))
        }
        Err(DbError::Conflict) => redirect("/sites?error=exists"),
        Err(DbError::LimitExceeded) => redirect("/sites?error=limit"),
        Err(DbError::NotFound) => redirect("/sites?error=invalid"),
        Err(error) => Err(error.into()),
    }
}

/// Redirects back to `page` after queueing work, or with why not.
fn after_change(page: &str, result: Result<(), DbError>) -> Page {
    match result {
        Ok(()) => redirect(page),
        Err(DbError::Conflict) => redirect(&format!("{page}?error=exists")),
        Err(DbError::LimitExceeded) => redirect(&format!("{page}?error=item_limit")),
        Err(DbError::NotFound) => not_found(),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod address_tests {
    use super::parse_addresses;

    #[test]
    fn accepts_ipv4_and_ipv6_in_any_separator() {
        let list = parse_addresses("203.0.113.7\n2001:db8::7, 203.0.113.8").expect("valid");
        assert_eq!(list.len(), 3);
        assert!(list[1].is_ipv6());
    }

    #[test]
    fn drops_duplicates_and_accepts_empty() {
        assert_eq!(
            parse_addresses("203.0.113.7 203.0.113.7").map(|l| l.len()),
            Some(1)
        );
        assert_eq!(parse_addresses("  ").map(|l| l.len()), Some(0));
    }

    #[test]
    fn rejects_markup_loopback_and_unspecified() {
        assert!(parse_addresses("<b>").is_none());
        assert!(parse_addresses("127.0.0.1").is_none());
        assert!(parse_addresses("::1").is_none());
        assert!(parse_addresses("0.0.0.0").is_none());
        assert!(parse_addresses("203.0.113.7 nope").is_none());
    }
}
