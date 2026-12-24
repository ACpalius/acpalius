//! `/api/v1`: JSON for billing systems. Changes are queued as jobs.

use acpalius_core::auth::{random_token, token_digest};
use acpalius_core::db::{self, DbError, panel, support};
use acpalius_core::models::{CageLimits, JobKind, Site};
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{Label, SiteId, SiteUser};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod metrics;

use crate::auth::api_key::ApiAuth;
use crate::auth::unix_now;
use crate::forms;
use crate::services::{self, Refused};
use crate::state::AppState;

#[derive(Debug, Clone, Copy)]
pub enum ApiError {
    Unauthorized,
    Forbidden,
    TooManyRequests,
    NotFound,
    Conflict,
    Invalid,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::Conflict => (StatusCode::CONFLICT, "conflict"),
            Self::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        (status, Json(json!({ "error": code }))).into_response()
    }
}

impl From<DbError> for ApiError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::NotFound => Self::NotFound,
            DbError::Conflict => Self::Conflict,
            error => {
                tracing::error!(%error, "API request failed");
                Self::Internal
            }
        }
    }
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites", get(list_sites).post(create_site))
        .route("/sites/{id}", get(get_site).delete(delete_site))
        .route("/sites/{id}/ssh-keys", get(list_keys).post(add_key))
        .route("/sites/{id}/ssh-keys/{key_id}", delete(remove_key))
        .route(
            "/sites/{id}/databases",
            get(list_databases).post(add_database),
        )
        .route(
            "/sites/{id}/databases/{database_id}",
            delete(remove_database),
        )
        .route("/sites/{id}/redis", get(get_redis).put(put_redis))
        .route("/sites/{id}/suspend", post(suspend_site))
        .route("/sites/{id}/resume", post(resume_site))
        .route("/sites/{id}/sso", post(single_sign_on))
        .route("/sites/{id}/limits", put(put_limits))
        .route("/jobs/{id}", get(get_job))
        .route("/metrics", get(metrics::show))
        .route("/openapi.json", get(openapi))
}

/// The description of this API; a test keeps it in step with the routes.
const OPENAPI: &str = include_str!("openapi.json");

async fn openapi(_: ApiAuth) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], OPENAPI).into_response()
}

async fn suspend_site(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let job = panel::set_suspended(&state.pool, id, true).await?;
    tracing::info!(api_key = %key.name, site_id = %id, "site suspended");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

async fn resume_site(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let job = panel::set_suspended(&state.pool, id, false).await?;
    tracing::info!(api_key = %key.name, site_id = %id, "site resumed");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

/// How long a sign-in link for a customer stays good.
const SSO_SECS: i64 = 5 * 60;

/// A one-use link that signs the site's manager in, for a billing system's
/// "open the panel" button. Never an administrator's account.
async fn single_sign_on(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    db::get_site(&state.pool, id).await?;
    let user = support::manager_of(&state.pool, id.get())
        .await?
        .ok_or(ApiError::Conflict)?;
    let token = random_token().map_err(|_| ApiError::Internal)?;
    let expires = unix_now() + SSO_SECS;
    support::create_link(
        &state.pool,
        &token_digest(&token),
        user,
        "",
        expires,
        Some(key.id),
    )
    .await?;
    tracing::info!(api_key = %key.name, site_id = %id, "sign-in link made");
    let body = json!({ "path": format!("/support/{token}"), "expires_in": SSO_SECS });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// The whole set, as a billing plan states it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PutLimits {
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    disk_limit_gb: u32,
    monthly_transfer_gb: u32,
}

async fn put_limits(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    input: Result<Json<PutLimits>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let input = body(input)?;
    let limits = CageLimits::with_quotas(
        input.memory_limit_mb,
        input.cpu_quota_pct,
        input.disk_limit_gb,
        input.monthly_transfer_gb,
    )
    .map_err(|_| ApiError::Invalid)?;
    // The four numbers are the API's; what Isolation set stays as it was.
    let current = acpalius_core::db::get_site(&state.pool, id).await?;
    let limits = limits.with_isolation(current.limits.isolation());
    let job = panel::set_site_limits(&state.pool, id, limits).await?;
    tracing::info!(api_key = %key.name, site_id = %id, "limits changed");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

fn site_id(raw: i64) -> Result<SiteId, ApiError> {
    SiteId::new(raw).map_err(|_| ApiError::NotFound)
}

#[derive(Serialize)]
struct SiteBody {
    id: SiteId,
    domain: String,
    framework: &'static str,
    php_version: &'static str,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    disk_limit_gb: u32,
    monthly_transfer_gb: u32,
    status: &'static str,
}

impl From<Site> for SiteBody {
    fn from(site: Site) -> Self {
        Self {
            id: site.id,
            domain: site.domain.as_str().to_owned(),
            framework: site.framework.as_str(),
            php_version: site.php_version.as_str(),
            memory_limit_mb: site.limits.memory_limit_mb(),
            cpu_quota_pct: site.limits.cpu_quota_pct(),
            disk_limit_gb: site.limits.disk_limit_gb(),
            monthly_transfer_gb: site.limits.monthly_transfer_gb(),
            status: site.status.as_str(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSite {
    domain: String,
    /// Derived from the domain when left out.
    site_user: Option<String>,
    framework: String,
    php_version: String,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
    disk_limit_gb: Option<u32>,
    monthly_transfer_gb: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddKey {
    name: String,
    public_key: String,
}

fn body<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    input
        .map(|Json(value)| value)
        .map_err(|_| ApiError::Invalid)
}

async fn list_sites(
    _: ApiAuth,
    State(state): State<AppState>,
) -> Result<Json<Vec<SiteBody>>, ApiError> {
    let sites = panel::list_sites(&state.pool).await?;
    Ok(Json(sites.into_iter().map(SiteBody::from).collect()))
}

async fn get_site(
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<SiteBody>, ApiError> {
    let site = db::get_site(&state.pool, site_id(id)?).await?;
    Ok(Json(site.into()))
}

async fn create_site(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    input: Result<Json<CreateSite>, JsonRejection>,
) -> Result<Response, ApiError> {
    let input = body(input)?;
    let mut site = forms::new_site_with_limits(
        &input.domain,
        &input.framework,
        &input.php_version,
        input.memory_limit_mb,
        input.cpu_quota_pct,
        input.disk_limit_gb.unwrap_or(CageLimits::DEFAULT_DISK_GB),
        input
            .monthly_transfer_gb
            .unwrap_or(CageLimits::DEFAULT_MONTHLY_TRANSFER_GB),
    )
    .map_err(|_| ApiError::Invalid)?;
    site.site_user = match input.site_user.as_deref() {
        Some(chosen) => SiteUser::parse(chosen.trim()).map_err(|_| ApiError::Invalid)?,
        None => panel::free_site_user(&state.pool, &site.domain).await?,
    };
    let (id, job) = panel::create_site(&state.pool, &site).await?;
    tracing::info!(api_key = %key.name, site_id = %id, "site requested");
    let reply = Json(json!({ "site_id": id, "job_id": job }));
    Ok((StatusCode::ACCEPTED, reply).into_response())
}

async fn delete_site(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let job = panel::request_site_job(&state.pool, id, JobKind::DeleteSite).await?;
    tracing::info!(api_key = %key.name, site_id = %id, "site deletion requested");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

async fn get_job(
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let job = db::get_job(&state.pool, id).await?;
    Ok(Json(json!({
        "id": job.id,
        "job_type": job.job_type,
        "status": job.status.as_str(),
        "log": job.log_output,
        "created_at": job.created_at,
        "finished_at": job.finished_at,
    }))
    .into_response())
}

async fn list_keys(
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    db::get_site(&state.pool, id).await?;
    let keys: Vec<_> = panel::list_ssh_keys(&state.pool, id)
        .await?
        .into_iter()
        .map(|key| {
            json!({
                "id": key.id,
                "name": key.name.as_str(),
                "public_key": key.key.as_str(),
                "fingerprint": key.key.fingerprint(),
                "created_at": key.created_at,
            })
        })
        .collect();
    Ok(Json(keys).into_response())
}

async fn add_key(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    input: Result<Json<AddKey>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let input = body(input)?;
    let name = Label::parse(&input.name).map_err(|_| ApiError::Invalid)?;
    let key = SshPublicKey::parse(&input.public_key).map_err(|_| ApiError::Invalid)?;
    let (key_id, job) = panel::add_ssh_key(&state.pool, id, &name, &key).await?;
    let detail = format!(
        "site {}: {} (API key {})",
        id.get(),
        key.fingerprint(),
        caller.id
    );
    acpalius_core::db::audit::record(&state.pool, "@api", "ssh.add", &detail, true).await?;
    let reply = Json(json!({ "key_id": key_id, "job_id": job }));
    Ok((StatusCode::ACCEPTED, reply).into_response())
}

async fn remove_key(
    ApiAuth(caller): ApiAuth,
    State(state): State<AppState>,
    Path((id, key_id)): Path<(i64, i64)>,
) -> Result<Response, ApiError> {
    let job = panel::delete_ssh_key(&state.pool, site_id(id)?, key_id).await?;
    let detail = format!("site {id}: key {key_id} (API key {})", caller.id);
    acpalius_core::db::audit::record(&state.pool, "@api", "ssh.remove", &detail, true).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

impl From<Refused> for ApiError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Invalid | Refused::NotInstalled => Self::Invalid,
            Refused::Db(error) => error.into(),
            Refused::Internal(error) => {
                tracing::error!(%error, "API request failed");
                Self::Internal
            }
        }
    }
}

async fn list_databases(
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    db::get_site(&state.pool, id).await?;
    let databases: Vec<_> = db::services::list_databases(&state.pool, id)
        .await?
        .into_iter()
        .map(|database| {
            json!({
                "database_id": database.id,
                "engine": database.engine().as_str(),
                "database": database.name.as_str(),
                "user": database.name.as_str(),
                "status": database.status.as_str(),
                "created_at": database.created_at,
            })
        })
        .collect();
    Ok(Json(databases).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddDatabase {
    engine: String,
    name: String,
    /// The user the application signs in as; the name of the database if left out.
    #[serde(default)]
    user: String,
}

async fn add_database(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    input: Result<Json<AddDatabase>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let input = body(input)?;
    let created =
        services::add_database(&state, id, &input.engine, &input.name, &input.user, None).await?;
    tracing::info!(api_key = %key.name, site_id = %id, database = %created.name, "database requested");
    let (host, port) = services::address(created.engine);
    let reply = Json(json!({
        "database_id": created.database_id,
        "job_id": created.job_id,
        "database": created.name.as_str(),
        "user": created.user.as_str(),
        "password": created.password,
        "host": host,
        "port": port,
    }));
    Ok((StatusCode::ACCEPTED, reply).into_response())
}

async fn remove_database(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path((id, database_id)): Path<(i64, i64)>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let job = db::services::request_database_removal(&state.pool, id, database_id).await?;
    tracing::info!(api_key = %key.name, site_id = %id, database_id, "database removal requested");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}

async fn get_redis(
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let site = db::get_site(&state.pool, id).await?;
    let memory = db::services::redis_memory_mb(&state.pool, id).await?;
    Ok(Json(json!({
        "enabled": site.redis_enabled,
        "memory_mb": memory.get(),
        "socket": id.redis_socket(&site.site_user),
    }))
    .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PutRedis {
    enabled: bool,
    memory_mb: u32,
}

async fn put_redis(
    ApiAuth(key): ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    input: Result<Json<PutRedis>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let input = body(input)?;
    let job = services::set_redis(&state, id, input.enabled, input.memory_mb).await?;
    tracing::info!(api_key = %key.name, site_id = %id, enabled = input.enabled, "Redis changed");
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}
