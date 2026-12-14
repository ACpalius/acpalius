//! The Databases and Cache tabs of a site, and the list of all databases.

use acpalius_core::db::services::{self as store, Database};
use acpalius_core::db::{self, DbError, panel};
use acpalius_core::models::{DbEngine, Site};
use acpalius_core::validation::SiteId;
use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::{Nothing, Page, PageQuery, Task, not_found, parse_site_id, redirect, render};
use crate::auth::session::{CurrentUser, Protected};
use crate::error::AppError;
use crate::i18n::{self, Texts};
use crate::installed::Installed;
use crate::services::{self, NewPassword, Refused};
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/databases", get(all_databases))
        .route("/sites/{id}/databases", get(databases_tab).post(create))
        .route("/sites/{id}/databases/{database}/delete", post(remove))
        .route("/sites/{id}/databases/{database}/password", post(password))
        .route("/sites/{id}/cache", get(cache_tab).post(save_cache))
}

/// A password to show on this response and never again.
struct Shown {
    name: String,
    password: String,
    host: &'static str,
    port: Option<u16>,
}

impl From<NewPassword> for Shown {
    fn from(new: NewPassword) -> Self {
        let (host, port) = services::address(new.engine);
        Self {
            name: new.name.as_str().to_owned(),
            password: new.password,
            host,
            port,
        }
    }
}

#[derive(Template)]
#[template(path = "web/site_databases.html")]
struct DatabasesTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    installed: Installed,
    tab: &'static str,
    site: Site,
    task: Option<Task>,
    databases: Vec<Database>,
    engines: Vec<DbEngine>,
    shown: Option<Shown>,
}

#[derive(Template)]
#[template(path = "web/site_cache.html")]
struct CacheTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    error: Option<&'static str>,
    installed: Installed,
    tab: &'static str,
    site: Site,
    task: Option<Task>,
    memory_mb: u32,
    socket: String,
}

struct Listed {
    site_id: SiteId,
    domain: String,
    database: Database,
}

#[derive(Template)]
#[template(path = "web/databases.html")]
struct AllTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    installed: Installed,
    databases: Vec<Listed>,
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

async fn latest_task(state: &AppState, site: SiteId) -> Result<Option<Task>, AppError> {
    Ok(panel::latest_job_for_site(&state.pool, site)
        .await?
        .map(Task::from))
}

async fn show_databases(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    site: Site,
    error: &str,
    shown: Option<Shown>,
) -> Page {
    let t = i18n::from_request(headers);
    render(&DatabasesTemplate {
        t,
        csrf: Some(user.csrf),
        error: t.error(error),
        installed: state.installed,
        tab: "databases",
        task: latest_task(state, site.id).await?,
        databases: store::list_databases(&state.pool, site.id).await?,
        engines: state.installed.engines(),
        site,
        shown,
    })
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
    show_databases(&state, &headers, user, site, &query.error, None).await
}

/// Back to a tab with the reason a change was not made.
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
    let form = request.form;
    match services::add_database(&state, site.id, &form.engine, form.name.trim()).await {
        Ok(new) => {
            tracing::info!(user = %request.user.username, site_id = %site.id, database = %new.name, "database requested");
            let shown = Some(new.into());
            show_databases(&state, &headers, request.user, site, "", shown).await
        }
        Err(reason) => refused(&format!("/sites/{}/databases", site.id), reason),
    }
}

async fn password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, database)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    match services::reset_password(&state, site.id, database).await {
        Ok(new) => {
            tracing::info!(user = %request.user.username, database = %new.name, "database password replaced");
            let shown = Some(new.into());
            show_databases(&state, &headers, request.user, site, "", shown).await
        }
        Err(reason) => refused(&format!("/sites/{}/databases", site.id), reason),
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
    let t = i18n::from_request(&headers);
    render(&CacheTemplate {
        t,
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        installed: state.installed,
        tab: "cache",
        task: latest_task(&state, site.id).await?,
        memory_mb: store::redis_memory_mb(&state.pool, site.id).await?.get(),
        socket: site.id.redis_socket(),
        site,
    })
}

#[derive(Deserialize)]
struct CacheForm {
    /// Absent when the box is not ticked.
    #[serde(default)]
    enabled: String,
    memory_mb: String,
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
    let tab = format!("/sites/{id}/cache");
    match services::set_redis(&state, id, enabled, memory).await {
        Ok(_) => {
            tracing::info!(user = %request.user.username, site_id = %id, enabled, "Redis changed");
            redirect(&tab)
        }
        Err(reason) => refused(&tab, reason),
    }
}

async fn all_databases(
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
    render(&AllTemplate {
        t: i18n::from_request(&headers),
        csrf: Some(user.csrf),
        installed: state.installed,
        databases,
    })
}
