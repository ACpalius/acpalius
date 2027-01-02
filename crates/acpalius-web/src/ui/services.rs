//! The Databases and Cache tabs of a site.

use acpalius_core::db::services as store;
use std::time::Duration;

use acpalius_core::db::{DbError, access, panel};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::{JobKind, Site};
use acpalius_core::validation::CacheExclusions;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::UserEdit;
use super::site::{Shown, SiteTemplate, return_to};
use super::{
    Nothing, Page, PageQuery, after_change, find_site, not_found, parse_site_id, redirect, render,
};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::services::{self, NewPassword, Refused};
use crate::state::AppState;
use acpalius_core::models::DbEngine;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/databases", get(databases_tab).post(create))
        .route("/sites/{id}/databases/{database}/delete", post(remove))
        .route("/sites/{id}/databases/users", post(create_user))
        .route(
            "/sites/{id}/databases/{database}/users/{user}",
            post(save_user),
        )
        .route(
            "/sites/{id}/databases/{database}/users/{user}/delete",
            post(remove_user),
        )
        .route("/sites/{id}/databases/{database}/open", post(open_manager))
        .route("/sites/{id}/cache", get(cache_tab).post(save_cache))
        .route("/sites/{id}/cache/flush", post(flush_cache))
        .route("/sites/{id}/cache/memcached", post(save_memcached))
        .route("/sites/{id}/cache/varnish", post(save_varnish))
        .route("/sites/{id}/cache/purge", post(purge_cache))
        .route("/sites/{id}/cache/pages", post(save_page_cache))
        .route("/sites/{id}/cache/warm", post(warm_cache))
}

impl From<NewPassword> for Shown {
    fn from(new: NewPassword) -> Self {
        let (host, port) = services::address(new.engine);
        Self {
            name: new.name.as_str().to_owned(),
            user: new.user.as_str().to_owned(),
            password: new.password,
            host,
            port,
        }
    }
}

/// Which form the databases tab has open.
#[derive(Default)]
struct DbView {
    add_database: bool,
    add_user: bool,
    /// `<database>-<user>` of the sign-in being changed.
    edit: String,
}

async fn show_databases(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    site: Site,
    error: &str,
    shown: Option<Shown>,
) -> Page {
    let view = DbView::default();
    show_databases_with(state, headers, user, site, error, shown, view).await
}

async fn show_databases_with(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    site: Site,
    error: &str,
    shown: Option<Shown>,
    view: DbView,
) -> Page {
    let mut page = SiteTemplate::new(state, user, headers, site, "databases", error).await?;
    page.databases = store::list_databases(&state.pool, page.site.id).await?;
    page.engines = state.installed.engines();
    page.db_add = match (view.add_database, view.add_user) {
        (true, _) => "database",
        (_, true) => "user",
        _ => "",
    };
    let wanted = view
        .edit
        .split_once('-')
        .and_then(|(database, user)| Some((database.parse().ok()?, user.parse().ok()?)));
    page.db_edit = wanted.and_then(|(database_id, user_id): (i64, i64)| {
        let database = page.databases.iter().find(|one| one.id == database_id)?;
        let (_, user, read_only) = database
            .accounts()
            .into_iter()
            .find(|(id, ..)| *id == user_id)?;
        Some(UserEdit {
            database_id,
            user_id,
            user: user.as_str().to_owned(),
            database: database.name.as_str().to_owned(),
            read_only,
            mariadb: database.engine() == DbEngine::Mariadb,
        })
    });
    page.shown = shown;
    if page.shown.is_some() {
        page.keep_task();
    }
    page.manager = super::manager_base(state, headers, Some(page.admin)).await?;
    render(&page)
}

async fn databases_tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let view = DbView {
        add_database: query.add == "database",
        add_user: query.add == "user",
        edit: query.edit.clone(),
    };
    show_databases_with(&state, &headers, user, site, &query.error, None, view).await
}

/// Back to a tab with the reason a change was not made.
/// Making the sign-in takes a moment: the engine is asked.
const OPEN_WAIT: Duration = Duration::from_secs(30);

fn refused(tab: &str, reason: Refused) -> Page {
    let code = match reason {
        Refused::Invalid => "invalid",
        Refused::NotInstalled => "not_installed",
        Refused::Db(DbError::Conflict) => "exists",
        Refused::Db(DbError::NotFound) => return not_found(),
        Refused::Db(error) => return Err(error.into()),
        Refused::Internal(error) => return Err(error.into()),
    };
    redirect(&format!("{tab}?error={code}"))
}

#[derive(Deserialize)]
struct DatabaseForm {
    engine: String,
    name: String,
    /// Empty: the same as the database name.
    #[serde(default)]
    user: String,
    /// Empty: a random one is made.
    #[serde(default)]
    password: String,
}

async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<DatabaseForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    // A site without PHP has no database.
    if !site.kind.runs_php() {
        return not_found();
    }
    let form = request.form;
    match services::add_database(
        &state,
        site.id,
        &form.engine,
        form.name.trim(),
        form.user.trim(),
        Some(&form.password),
    )
    .await
    {
        Ok(new) => {
            tracing::info!(user = %request.user.username, site_id = %site.id, database = %new.name, "database requested");
            let shown = Some(new.into());
            show_databases(&state, &headers, request.user, site, "", shown).await
        }
        Err(reason) => refused(&format!("/sites/{}/databases", site.id), reason),
    }
}

#[derive(Deserialize)]
struct UserForm {
    /// Empty: the password stays, unless `generate` is sent.
    #[serde(default)]
    password: String,
    #[serde(default)]
    generate: String,
    /// `ro` or `rw`.
    #[serde(default)]
    access: String,
}

#[derive(Deserialize)]
struct NewUserForm {
    database: i64,
    user: String,
    /// Empty: a random one is made.
    #[serde(default)]
    password: String,
    #[serde(default)]
    access: String,
}

async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<NewUserForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = request.form;
    match services::add_user(
        &state,
        site.id,
        form.database,
        form.user.trim(),
        Some(&form.password),
        form.access == "ro",
    )
    .await
    {
        Ok(new) => {
            tracing::info!(user = %request.user.username, database = %new.name, "database user requested");
            let shown = Some(new.into());
            show_databases(&state, &headers, request.user, site, "", shown).await
        }
        Err(reason) => refused(&format!("/sites/{}/databases", site.id), reason),
    }
}

async fn save_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, database, account)): Path<(String, i64, i64)>,
    request: Protected<UserForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/databases", site.id);
    let form = request.form;
    let password = if form.generate == "yes" {
        Some("")
    } else {
        Some(form.password.as_str()).filter(|typed| !typed.is_empty())
    };
    let read_only = form.access == "ro";
    match services::edit_user(&state, site.id, database, account, password, read_only).await {
        Ok(Some(new)) => {
            tracing::info!(user = %request.user.username, database = %new.name, "database password replaced");
            let shown = Some(new.into());
            show_databases(&state, &headers, request.user, site, "", shown).await
        }
        Ok(None) => redirect(&tab),
        Err(reason) => refused(&tab, reason),
    }
}

async fn remove_user(
    State(state): State<AppState>,
    Path((id, database, account)): Path<(String, i64, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/databases", site.id);
    tracing::info!(user = %request.user.username, database, "database user removal requested");
    match store::request_database_user_removal(&state.pool, site.id, database, account).await {
        Ok(_) => redirect(&tab),
        Err(reason) => refused(&tab, reason.into()),
    }
}

/// Opens one database in the manager, signed in: the daemon makes a one-time
/// sign-in and the browser is sent to the manager's page that uses it.
async fn open_manager(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, database)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/databases", site.id);
    let admin = request.user.is_admin();
    let Some(link) = super::manager_base(&state, &headers, Some(admin)).await? else {
        return redirect(&format!("{tab}?error=manager_off"));
    };
    // An administrator's click turns it on with the program chosen before.
    let setting =
        acpalius_core::db::config::setting(&state.pool, acpalius_core::admin::DB_MANAGER_SETTING)
            .await?;
    if admin && !matches!(setting.as_deref(), Some("on" | "idle")) {
        let order = DaemonRequest::SetDbManager {
            enabled: true,
            tool: link.tool,
        };
        let reply = ipc_client::request(&state.daemon_socket, order, OPEN_WAIT).await;
        let on = matches!(reply, Some(DaemonResponse::Done));
        audit::record(
            &state,
            request.user.username.as_str(),
            "dbmanager.on",
            link.tool.as_str(),
            on,
        )
        .await;
        if !on {
            return redirect(&format!("{tab}?error=manager_off"));
        }
    }
    let order = DaemonRequest::OpenDbManager {
        site_id: site.id,
        database_id: database,
    };
    let reply = ipc_client::request(&state.daemon_socket, order, OPEN_WAIT).await;
    let (success, detail) = match &reply {
        Some(DaemonResponse::DbManagerLogin { .. }) => (true, "opened"),
        Some(DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        }) => (false, "not found"),
        _ => (false, "refused"),
    };
    audit::record(
        &state,
        request.user.username.as_str(),
        "database.open",
        &format!("site {} database {database}: {detail}", site.id),
        success,
    )
    .await;
    match reply {
        Some(DaemonResponse::DbManagerLogin { token })
            if token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            // Tells the sign-in page that this browser asked, so it does not
            // ask again. Cookies are shared by the ports of one host.
            let mut response = redirect(&link.sign_in(&token))?;
            if let Ok(value) = HeaderValue::from_str(&format!(
                "acp_db_open={token}; Path=/acp-login.php; HttpOnly; SameSite=Strict; Max-Age=120"
            )) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            Ok(response)
        }
        Some(DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        }) => not_found(),
        Some(DaemonResponse::Error {
            code: ErrorCode::Unsupported,
            ..
        }) => redirect(&format!("{tab}?error=manager_tool")),
        _ => redirect(&format!("{tab}?error=manager_failed")),
    }
}

#[derive(Deserialize)]
struct RemoveForm {
    #[serde(default)]
    confirm: String,
}

async fn remove(
    State(state): State<AppState>,
    Path((id, database)): Path<(String, i64)>,
    request: Protected<RemoveForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/databases", site.id);
    let Some(found) = store::list_databases(&state.pool, site.id)
        .await?
        .into_iter()
        .find(|candidate| candidate.id == database)
    else {
        return not_found();
    };
    if request.form.confirm.trim() != found.name.as_str() {
        return redirect(&format!("{tab}?error=confirm_name"));
    }
    tracing::info!(user = %request.user.username, database = %found.name, "database removal requested");
    match store::request_database_removal(&state.pool, site.id, database).await {
        Ok(_) => redirect(&tab),
        Err(reason) => refused(&tab, reason.into()),
    }
}

async fn cache_tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let mut page = SiteTemplate::new(&state, user, &headers, site, "cache", &query.error).await?;
    page.redis_memory_mb = store::redis_memory_mb(&state.pool, page.site.id)
        .await?
        .get();
    page.memcached_mb = store::memcached_mb(&state.pool, page.site.id).await?;
    page.exclusions = access::cache_exclusions(&state.pool, page.site.id)
        .await?
        .text();
    let kept = access::access(&state.pool, page.site.id).await?;
    page.page_cache = kept.page_cache;
    page.page_cache_days = kept.page_cache_days;
    page.page_cache_skip = kept.page_cache_skip;
    render(&page)
}

#[derive(Deserialize)]
struct VarnishForm {
    /// Absent when the box is not ticked.
    #[serde(default)]
    enabled: String,
    #[serde(default)]
    exclusions: String,
}

async fn save_varnish(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<VarnishForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let form = request.form;
    let enabled = form.enabled == "yes";
    let tab = format!("/sites/{id}/cache");
    let Ok(exclusions) = CacheExclusions::parse(&form.exclusions.replace("\r\n", "\n")) else {
        return redirect(&format!("{tab}?error=invalid"));
    };
    // Turning it off must work even after the package was removed.
    if enabled && !state.installed.varnish {
        return redirect(&format!("{tab}?error=not_installed"));
    }
    tracing::info!(user = %request.user.username, site_id = %id, enabled, "Varnish changed");
    match access::set_varnish(&state.pool, id, enabled, &exclusions).await {
        Ok(_) => redirect(&tab),
        Err(reason) => refused(&tab, reason.into()),
    }
}

async fn purge_cache(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/cache", site.id);
    let kept = access::access(&state.pool, site.id).await?;
    if !site.varnish_enabled && !kept.page_cache {
        return redirect(&format!("{tab}?error=invalid"));
    }
    tracing::info!(user = %request.user.username, site_id = %site.id, "cache purge requested");
    let result = panel::request_site_job(&state.pool, site.id, JobKind::PurgeVarnish).await;
    after_change(&tab, result.map(drop))
}

#[derive(Deserialize)]
struct PageCacheForm {
    /// `off`, `short` or `static`.
    mode: String,
    #[serde(default)]
    days: String,
    #[serde(default)]
    skip: String,
}

async fn save_page_cache(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<PageCacheForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let form = request.form;
    let tab = format!("/sites/{id}/cache");
    let invalid = || redirect(&format!("{tab}?error=invalid"));
    let days = match form.mode.as_str() {
        "off" | "short" => 0,
        "static" => match form.days.trim().parse::<u16>() {
            Ok(days) if (1..=access::MAX_CACHE_DAYS).contains(&days) => days,
            _ => return invalid(),
        },
        _ => return invalid(),
    };
    let Some(skip) = access::cache_skip(&form.skip) else {
        return invalid();
    };
    let enabled = form.mode != "off";
    tracing::info!(user = %request.user.username, site_id = %id, mode = %form.mode, "page cache changed");
    let result = access::set_page_cache(&state.pool, id, enabled, days, &skip).await;
    after_change(&tab, result.map(drop))
}

/// Asks the daemon to visit the site's pages, so that the first visitor
/// already finds them kept.
async fn warm_cache(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = format!("/sites/{}/cache", site.id);
    tracing::info!(user = %request.user.username, site_id = %site.id, "cache warming requested");
    let order = DaemonRequest::WarmCache { site_id: site.id };
    match ipc_client::request(&state.daemon_socket, order, Duration::from_secs(20)).await {
        Some(DaemonResponse::Done) => redirect(&tab),
        _ => redirect(&format!("{tab}?error=refused")),
    }
}

#[derive(Deserialize)]
struct CacheForm {
    /// Absent when the box is not ticked.
    #[serde(default)]
    enabled: String,
    memory_mb: String,
    #[serde(default)]
    back: String,
}

async fn save_cache(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<CacheForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let form = request.form;
    let enabled = form.enabled == "yes";
    // An unparsable number becomes 0, which the limits reject.
    let memory = form.memory_mb.trim().parse().unwrap_or(0);
    let tab = return_to(id, &form.back, "cache");
    match services::set_redis(&state, id, enabled, memory).await {
        Ok(_) => {
            tracing::info!(user = %request.user.username, site_id = %id, enabled, "Redis changed");
            redirect(&tab)
        }
        Err(reason) => refused(&tab, reason),
    }
}

#[derive(Deserialize)]
struct MemcachedForm {
    /// Absent when the box is not ticked.
    #[serde(default)]
    enabled: String,
    memcached_mb: String,
}

async fn save_memcached(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<MemcachedForm>,
) -> Page {
    let Some(id) = parse_site_id(&id) else {
        return not_found();
    };
    let enabled = request.form.enabled == "yes";
    // An unparsable number becomes 0, which the limits reject.
    let memory = request.form.memcached_mb.trim().parse().unwrap_or(0);
    let tab = format!("/sites/{id}/cache");
    match services::set_memcached(&state, id, enabled, memory).await {
        Ok(_) => {
            tracing::info!(user = %request.user.username, site_id = %id, enabled, "Memcached changed");
            redirect(&tab)
        }
        Err(reason) => refused(&tab, reason),
    }
}

#[derive(Deserialize)]
struct FlushForm {
    #[serde(default)]
    back: String,
}

async fn flush_cache(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<FlushForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let tab = return_to(site.id, &request.form.back, "cache");
    if !site.redis_enabled {
        return redirect(&format!("{tab}?error=invalid"));
    }
    tracing::info!(user = %request.user.username, site_id = %site.id, "Redis flush requested");
    let result = panel::request_site_job(&state.pool, site.id, JobKind::FlushRedis).await;
    after_change(&tab, result.map(drop))
}
