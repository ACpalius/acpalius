//! The Backups tab: a site's backups on this server, AWS S3 or Cloudflare R2.
//! A person starts a backup, picks the schedule, restores one with a click,
//! or asks for a file to download. Everything is queued in `state.db` and done
//! by the daemon in the background; the page never names a path. A download
//! is a file the daemon prepared in a folder of its own, handed out here under
//! a name that comes from the backup, never from the request.

use acpalius_core::backup::{
    BackupFrequency, BackupOrigin, BackupRun, BackupScope, BackupSettings, BackupTarget,
    BackupTask, Policy, RunItem, TaskAction, TaskStatus,
};
use acpalius_core::db::{DbError, backup as store};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde::Deserialize;
use tokio_util::io::ReaderStream;

use super::site::SiteTemplate;
use super::{AppError, Nothing, Page, PageQuery, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;

/// How many tasks the page lists.
const RECENT_TASKS: i64 = 8;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/backups", get(tab).post(start))
        .route("/sites/{id}/backups/policy", post(save_policy))
        .route("/sites/{id}/backups/file/{task}", get(file))
        .route("/sites/{id}/backups/{run}/restore", post(restore))
        .route("/sites/{id}/backups/{run}/delete", post(delete))
        .route("/sites/{id}/backups/{run}/download", post(prepare))
}

/// A part of a backup, and the download that is ready for it.
pub(super) struct Part {
    pub name: String,
    /// `files` or `database`, for the label.
    pub kind: &'static str,
    /// The database's name; empty for the files.
    pub label: String,
    pub size: String,
    /// A prepared download of it, if there is one.
    pub ready: Option<i64>,
}

pub(super) struct Row {
    pub id: i64,
    pub place: String,
    pub scope: &'static str,
    pub origin: &'static str,
    pub when: String,
    pub size: String,
    pub parts: Vec<Part>,
}

pub(super) struct Activity {
    pub action: &'static str,
    pub place: String,
    pub status: &'static str,
    pub message: String,
    pub when: String,
}

pub(super) struct BackupsPage {
    pub rows: Vec<Row>,
    pub activity: Vec<Activity>,
    pub policy: Policy,
    /// The places the administrator switched on.
    pub places: Vec<String>,
    pub window: (u8, u8),
    /// Something is waiting or running, so the page keeps asking.
    pub open: bool,
    pub has_database: bool,
    pub frequency: &'static str,
    pub scope: &'static str,
    /// What the most a site may keep is, written for the field.
    pub keep_hint: String,
}

fn place(target: BackupTarget) -> &'static str {
    target.as_str()
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn scope_key(scope: BackupScope) -> &'static str {
    match scope {
        BackupScope::All => "all",
        BackupScope::Files => "files",
        BackupScope::Databases => "databases",
    }
}

fn origin_key(origin: BackupOrigin) -> &'static str {
    match origin {
        BackupOrigin::Manual => "manual",
        BackupOrigin::Scheduled => "scheduled",
        BackupOrigin::Safety => "safety",
    }
}

fn action_key(action: TaskAction) -> &'static str {
    match action {
        TaskAction::Backup => "backup",
        TaskAction::Restore => "restore",
        TaskAction::Delete => "delete",
        TaskAction::Download => "download",
    }
}

fn status_key(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Pending => "pending",
        TaskStatus::Running => "running",
        TaskStatus::Done => "done",
        TaskStatus::Failed => "failed",
    }
}

fn part(item: &RunItem, run: &BackupRun, tasks: &[BackupTask]) -> Part {
    let database = item.name.strip_prefix("db_");
    let ready = tasks
        .iter()
        .find(|task| {
            task.action == TaskAction::Download
                && task.status == TaskStatus::Done
                && task.run_id == Some(run.id)
                && task.item == item.name
                && !task.result.is_empty()
        })
        .map(|task| task.id);
    Part {
        name: item.name.clone(),
        kind: if database.is_some() {
            "database"
        } else {
            "files"
        },
        label: database.unwrap_or_default().to_owned(),
        size: human(item.bytes),
        ready,
    }
}

async fn load(state: &AppState, site: &Site) -> Result<BackupsPage, AppError> {
    let settings = store::settings(&state.pool).await?;
    let policy = store::policy(&state.pool, site.id).await?;
    let runs = store::runs(&state.pool, site.id).await?;
    let tasks = store::tasks(&state.pool, site.id, 60).await?;
    let has_database = !acpalius_core::db::services::list_databases(&state.pool, site.id)
        .await?
        .is_empty();
    let rows = runs
        .iter()
        .rev()
        .map(|run| Row {
            id: run.id,
            place: place(run.target).to_owned(),
            scope: scope_key(run.scope),
            origin: origin_key(run.origin),
            when: run.created_at.clone(),
            size: human(run.bytes),
            parts: run
                .items
                .iter()
                .map(|item| part(item, run, &tasks))
                .collect(),
        })
        .collect();
    let activity = tasks
        .iter()
        .take(usize::try_from(RECENT_TASKS).unwrap_or(8))
        .map(|task| Activity {
            action: action_key(task.action),
            place: BackupTarget::parse(&task.target)
                .map_or(String::new(), |target| place(target).to_owned()),
            status: status_key(task.status),
            message: task.message.clone(),
            when: task.created_at.clone(),
        })
        .collect();
    let open = tasks
        .iter()
        .any(|task| matches!(task.status, TaskStatus::Pending | TaskStatus::Running));
    Ok(BackupsPage {
        rows,
        activity,
        places: settings
            .enabled_targets()
            .into_iter()
            .map(|target| place(target).to_owned())
            .collect(),
        window: (settings.window_start, settings.window_end),
        open,
        has_database,
        frequency: match policy.frequency {
            BackupFrequency::Daily => "daily",
            BackupFrequency::Weekly => "weekly",
            BackupFrequency::Monthly => "monthly",
        },
        scope: scope_key(policy.scope),
        keep_hint: format!("1 - {}", settings.max_keep),
        policy,
    })
}

/// A proxy has nothing on this server to back up.
fn backs_up(site: &Site) -> bool {
    site.kind.upstream().is_none()
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let backups = load(&state, &site).await?;
    let mut page = SiteTemplate::new(&state, user, &headers, site, "backups", &query.error).await?;
    page.backups = Some(backups);
    render(&page)
}

fn back(site: SiteId, code: &str) -> String {
    if code.is_empty() {
        format!("/sites/{site}/backups")
    } else {
        format!("/sites/{site}/backups?error={code}")
    }
}

/// How a refused change is told to the person.
fn refusal(site: SiteId, error: DbError) -> Page {
    match error {
        DbError::NotFound => redirect(&back(site, "backup_gone")),
        DbError::LimitExceeded => redirect(&back(site, "backup_limit")),
        DbError::Conflict => redirect(&back(site, "conflict")),
        other => Err(other.into()),
    }
}

#[derive(Deserialize)]
struct StartForm {
    target: String,
    #[serde(default)]
    scope: String,
}

async fn start(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<StartForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let (Ok(target), Ok(scope)) = (
        BackupTarget::parse(&request.form.target),
        BackupScope::parse(&request.form.scope),
    ) else {
        return redirect(&back(site.id, "invalid"));
    };
    let settings = store::settings(&state.pool).await?;
    if !settings.enabled(target) {
        return redirect(&back(site.id, "backup_place"));
    }
    let queued =
        store::queue_backup(&state.pool, site.id, target, scope, BackupOrigin::Manual).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "backup.run",
        &format!("site {}: {} {}", site.id, target.as_str(), scope.as_str()),
        queued.is_ok(),
    )
    .await;
    match queued {
        Ok(_) => redirect(&back(site.id, "")),
        Err(error) => refusal(site.id, error),
    }
}

#[derive(Deserialize)]
struct PolicyForm {
    #[serde(default)]
    enabled: String,
    frequency: String,
    #[serde(default)]
    weekday: String,
    scope: String,
    keep: String,
    #[serde(default)]
    local: String,
    #[serde(default)]
    s3: String,
    #[serde(default)]
    r2: String,
}

fn policy_of(form: &PolicyForm, settings: &BackupSettings) -> Result<Policy, &'static str> {
    let mut targets = Vec::new();
    for (checked, target) in [
        (&form.local, BackupTarget::Local),
        (&form.s3, BackupTarget::S3),
        (&form.r2, BackupTarget::R2),
    ] {
        if checked == "yes" {
            if !settings.enabled(target) {
                return Err("backup_place");
            }
            targets.push(target);
        }
    }
    let policy = Policy {
        enabled: form.enabled == "yes",
        frequency: BackupFrequency::parse(&form.frequency).map_err(|_| "invalid")?,
        weekday: if form.weekday.is_empty() {
            0
        } else {
            form.weekday.parse().map_err(|_| "backup_range")?
        },
        scope: BackupScope::parse(&form.scope).map_err(|_| "invalid")?,
        keep: form.keep.trim().parse().map_err(|_| "backup_range")?,
        targets,
    };
    policy.check(settings).map_err(|_| "backup_range")?;
    Ok(policy)
}

async fn save_policy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<PolicyForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let settings = store::settings(&state.pool).await?;
    let policy = match policy_of(&request.form, &settings) {
        Ok(policy) => policy,
        Err(code) => return redirect(&back(site.id, code)),
    };
    let saved = store::set_policy(&state.pool, site.id, &policy).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "backup.policy",
        &format!(
            "site {}: {} {} keep {}",
            site.id,
            if policy.enabled { "on" } else { "off" },
            policy.targets_text(),
            policy.keep
        ),
        saved.is_ok(),
    )
    .await;
    match saved {
        Ok(()) => redirect(&back(site.id, "")),
        Err(error) => refusal(site.id, error),
    }
}

async fn restore(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let queued = store::queue_restore(&state.pool, site.id, run).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "backup.restore",
        &format!("site {} backup {run}", site.id),
        queued.is_ok(),
    )
    .await;
    match queued {
        Ok(_) => redirect(&back(site.id, "")),
        Err(error) => refusal(site.id, error),
    }
}

async fn delete(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let queued = store::queue_delete(&state.pool, site.id, run).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "backup.delete",
        &format!("site {} backup {run}", site.id),
        queued.is_ok(),
    )
    .await;
    match queued {
        Ok(_) => redirect(&back(site.id, "")),
        Err(error) => refusal(site.id, error),
    }
}

#[derive(Deserialize)]
struct PrepareForm {
    item: String,
}

async fn prepare(
    State(state): State<AppState>,
    Path((id, run)): Path<(String, i64)>,
    request: Protected<PrepareForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let queued = store::queue_download(&state.pool, site.id, run, &request.form.item).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "backup.download",
        &format!("site {} backup {run} {}", site.id, request.form.item),
        queued.is_ok(),
    )
    .await;
    match queued {
        Ok(_) => redirect(&back(site.id, "")),
        Err(error) => refusal(site.id, error),
    }
}

/// A prepared download. Which file is decided by the task and its backup, not
/// by the request; the folder is the daemon's own and a link in it is refused.
async fn file(State(state): State<AppState>, Path((id, task)): Path<(String, i64)>) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    if !backs_up(&site) {
        return not_found();
    }
    let Ok(task) = store::task(&state.pool, site.id, task).await else {
        return not_found();
    };
    let ready = task.action == TaskAction::Download
        && task.status == TaskStatus::Done
        && task.result.len() == 24
        && task.result.bytes().all(|b| b.is_ascii_hexdigit());
    let Some(run_id) = task.run_id.filter(|_| ready) else {
        return not_found();
    };
    let Ok(run) = store::run(&state.pool, site.id, run_id).await else {
        return not_found();
    };
    let Some(item) = run.items.iter().find(|item| item.name == task.item) else {
        return not_found();
    };
    let path = state
        .backup_downloads
        .join(&task.result)
        .join(item.file_name());
    let Ok(info) = tokio::fs::symlink_metadata(&path).await else {
        return not_found();
    };
    if !info.is_file() {
        return not_found();
    }
    let Ok(opened) = tokio::fs::File::open(&path).await else {
        return not_found();
    };
    let name = format!(
        "{}-{}-{}",
        site.domain,
        run.created_at.replace([':', ' '], "-"),
        item.file_name()
    );
    let mut response = Body::from_stream(ReaderStream::new(opened)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(length) = HeaderValue::from_str(&info.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, length);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    *response.status_mut() = StatusCode::OK;
    Ok(response)
}
