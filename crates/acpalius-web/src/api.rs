//! `/api/v1`: JSON for billing systems. Changes are queued as jobs.

use acpalius_core::db::{self, DbError, panel};
use acpalius_core::models::{JobKind, Site};
use acpalius_core::ssh::SshPublicKey;
use acpalius_core::validation::{Label, SiteId};
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::auth::api_key::ApiAuth;
use crate::forms;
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
        .route("/jobs/{id}", get(get_job))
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
            status: site.status.as_str(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSite {
    domain: String,
    framework: String,
    php_version: String,
    memory_limit_mb: u32,
    cpu_quota_pct: u32,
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
    let site = forms::new_site(
        &input.domain,
        &input.framework,
        &input.php_version,
        input.memory_limit_mb,
        input.cpu_quota_pct,
    )
    .map_err(|_| ApiError::Invalid)?;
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
    _: ApiAuth,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    input: Result<Json<AddKey>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = site_id(id)?;
    let input = body(input)?;
    let name = Label::parse(&input.name).map_err(|_| ApiError::Invalid)?;
    let key = SshPublicKey::parse(&input.public_key).map_err(|_| ApiError::Invalid)?;
    let (key_id, job) = panel::add_ssh_key(&state.pool, id, &name, &key).await?;
    let reply = Json(json!({ "key_id": key_id, "job_id": job }));
    Ok((StatusCode::ACCEPTED, reply).into_response())
}

async fn remove_key(
    _: ApiAuth,
    State(state): State<AppState>,
    Path((id, key_id)): Path<(i64, i64)>,
) -> Result<Response, ApiError> {
    let job = panel::delete_ssh_key(&state.pool, site_id(id)?, key_id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "job_id": job }))).into_response())
}
