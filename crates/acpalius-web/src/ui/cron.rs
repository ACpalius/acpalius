//! The Cron Jobs tab: typed scheduled tasks that run as timers inside the
//! site's cage. A task is stored in `state.db` and built by the daemon; the
//! page never carries a command line, only the parts of a typed task.

use std::time::Duration;

use acpalius_core::cron::{
    ConsoleCommand, CronRun, MAX_JOBS_PER_SITE, Preset, Project, RunState, Schedule, ScriptPath,
    Task, TaskArgs, format_time, parse_line,
};
use acpalius_core::db::{DbError, cron as store};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::{Framework, SiteStatus};
use acpalius_core::validation::{SiteId, ValidationError};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Nothing, Page, PageQuery, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;

/// The daemon reads systemd for this; the page does not wait long for it.
const STATUS_WAIT: Duration = Duration::from_secs(3);

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/cron", get(tab).post(create))
        .route("/sites/{id}/cron/{job}/toggle", post(toggle))
        .route("/sites/{id}/cron/{job}/delete", post(delete))
        .route("/sites/{id}/cron/{job}/run", post(run))
        .route("/sites/{id}/cron/{job}/log", post(output))
}

/// One line of the table.
pub(super) struct Row {
    pub id: i64,
    pub kind: &'static str,
    pub command: String,
    pub schedule: String,
    pub enabled: bool,
    pub run_requested: bool,
    /// `never`, `running`, `ok` or `failed`.
    pub state: &'static str,
    pub exit_code: Option<i32>,
    pub last_run: String,
    pub next_run: String,
}

/// What the form holds, so a refused task is not lost.
#[derive(Default, Clone)]
pub(super) struct Form {
    pub kind: String,
    pub script: String,
    pub command: String,
    pub args: String,
    pub preset: String,
    pub schedule: String,
    /// The pasted commands of the simple form, one per line.
    pub line: String,
}

pub(super) struct CronPage {
    /// The detailed form instead of the one with a command box.
    pub advanced: bool,
    pub rows: Vec<Row>,
    pub form: Form,
    pub presets: Vec<(&'static str, &'static str)>,
    pub framework: Framework,
    /// Tasks may be added: the site is set up and has room.
    pub can_add: bool,
    /// The daemon did not say how the tasks ran.
    pub status_missing: bool,
    pub max_jobs: i64,
    /// The output asked for, if any.
    pub output: Option<String>,
}

/// Shows what a task printed. A POST, so that a role that may only look cannot
/// read it: a task's output can hold anything.
async fn output(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, job)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let order = DaemonRequest::CronLog {
        site_id: site.id,
        job,
    };
    let reply = ipc_client::request(&state.daemon_socket, order, STATUS_WAIT).await;
    let Some(DaemonResponse::CronLog { text }) = reply else {
        return redirect(&format!("/sites/{}/cron?error=invalid", site.id));
    };
    let form = Form {
        preset: Preset::EveryFiveMinutes.key().to_owned(),
        ..Form::default()
    };
    let mut cron = page_for(&state, &site, form).await?;
    cron.output = Some(text);
    let mut page = SiteTemplate::new(&state, request.user, &headers, site, "cron", "").await?;
    page.cron = Some(cron);
    render(&page)
}

fn row(job: &acpalius_core::cron::CronJob, run: Option<&CronRun>) -> Row {
    let state = match run.map(|run| run.state) {
        Some(RunState::Running) => "running",
        Some(RunState::Succeeded) => "ok",
        Some(RunState::Failed) => "failed",
        Some(RunState::Never) | None => "never",
    };
    Row {
        id: job.id,
        kind: job.task.kind(),
        // `php` stands for the site's own version.
        command: job.task.describe(),
        schedule: job.schedule.as_str().to_owned(),
        enabled: job.enabled,
        run_requested: job.run_requested,
        state,
        exit_code: run.and_then(|run| run.exit_code),
        last_run: run
            .and_then(|run| run.last_run)
            .map(format_time)
            .unwrap_or_default(),
        next_run: run
            .and_then(|run| run.next_run)
            .map(format_time)
            .unwrap_or_default(),
    }
}

async fn runs(state: &AppState, site: acpalius_core::validation::SiteId) -> Option<Vec<CronRun>> {
    match ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::CronStatus { site_id: site },
        STATUS_WAIT,
    )
    .await?
    {
        DaemonResponse::Cron { runs } => Some(runs),
        _ => None,
    }
}

async fn page_for(
    state: &AppState,
    site: &acpalius_core::models::Site,
    form: Form,
) -> Result<CronPage, super::AppError> {
    let jobs = store::list(&state.pool, site.id).await?;
    let status = runs(state, site.id).await;
    let rows = jobs
        .iter()
        .map(|job| {
            let run = status
                .as_ref()
                .and_then(|runs| runs.iter().find(|run| run.id == job.id));
            row(job, run)
        })
        .collect();
    Ok(CronPage {
        advanced: false,
        rows,
        form,
        presets: Preset::ALL
            .into_iter()
            .map(|preset| (preset.key(), preset.expression()))
            .collect(),
        framework: site.framework,
        can_add: site.status == SiteStatus::Active && (jobs.len() as i64) < MAX_JOBS_PER_SITE,
        status_missing: status.is_none() && !jobs.is_empty(),
        max_jobs: MAX_JOBS_PER_SITE,
        output: None,
    })
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PageQuery>,
    Query(mode): Query<ModeQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = Form {
        preset: Preset::EveryFiveMinutes.key().to_owned(),
        ..Form::default()
    };
    let mut cron = page_for(&state, &site, form).await?;
    cron.advanced = mode.mode == "advanced";
    let mut page = SiteTemplate::new(&state, user, &headers, site, "cron", &query.error).await?;
    page.cron = Some(cron);
    render(&page)
}

#[derive(Deserialize)]
struct ModeQuery {
    #[serde(default)]
    mode: String,
}

#[derive(Deserialize)]
struct TaskForm {
    /// `auto` for the command box, else the task type of the detailed form.
    kind: String,
    #[serde(default)]
    line: String,
    #[serde(default)]
    script: String,
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: String,
    #[serde(default)]
    preset: String,
    #[serde(default)]
    schedule: String,
}

/// The typed task and schedule of a form, or why they are refused.
fn parse(form: &TaskForm, framework: Framework) -> Result<(Task, Schedule), ValidationError> {
    let task = match form.kind.as_str() {
        "php_script" => Task::PhpScript {
            script: ScriptPath::parse(form.script.trim())?,
            args: TaskArgs::parse(&form.args)?,
        },
        "laravel_schedule" => Task::LaravelSchedule,
        "symfony_console" => Task::SymfonyConsole {
            command: ConsoleCommand::parse(form.command.trim())?,
            args: TaskArgs::parse(&form.args)?,
        },
        _ => return Err(ValidationError::Unsupported("task kind")),
    };
    if !task.fits(framework) {
        return Err(ValidationError::Cron(
            "that kind of task is not for this kind of site",
        ));
    }
    Ok((task, chosen_schedule(form)?))
}

/// A task with the line of the command box it came from; 0 for the detailed form.
type Wanted = (usize, Task, Schedule);

/// The tasks of the command box, one per line. A line's own schedule wins over
/// the one picked beside it. A refusal names its line.
fn parse_lines(
    form: &TaskForm,
    site: &acpalius_core::models::Site,
) -> Result<Vec<Wanted>, (usize, ValidationError)> {
    let folder = format!(
        "/home/{}/htdocs/{}",
        site.site_user.as_str(),
        site.domain.as_str()
    );
    let project = Project {
        domain: &site.domain,
        folder: &folder,
        framework: site.framework,
    };
    let mut tasks = Vec::new();
    for (number, line) in (1..).zip(form.line.lines().map(str::trim)) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |error| (number, error);
        let (task, own) = parse_line(line, &project).map_err(at)?;
        let schedule = match own {
            Some(schedule) => schedule,
            None => chosen_schedule(form).map_err(at)?,
        };
        tasks.push((number, task, schedule));
        if tasks.len() as i64 > MAX_JOBS_PER_SITE {
            return Err((0, ValidationError::Cron("at most 20 tasks at once")));
        }
    }
    if tasks.is_empty() {
        return Err((0, ValidationError::Cron("the command is empty")));
    }
    Ok(tasks)
}

fn chosen_schedule(form: &TaskForm) -> Result<Schedule, ValidationError> {
    match Preset::from_key(&form.preset) {
        Some(preset) => Schedule::from_preset(preset),
        None => Schedule::parse(&form.schedule),
    }
}

/// A PHP task whose file is not in the project folder would only fail later with
/// "Could not open input file". When the daemon cannot be asked, the task is let through.
async fn script_exists(state: &AppState, site: SiteId, task: &Task) -> bool {
    let Task::PhpScript { script, .. } = task else {
        return true;
    };
    let order = DaemonRequest::CronCheck {
        site_id: site,
        script: script.as_str().to_owned(),
    };
    !matches!(
        ipc_client::request(&state.daemon_socket, order, STATUS_WAIT).await,
        Some(DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        })
    )
}

async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<TaskForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    // A site without PHP has nothing to schedule.
    if !site.kind.runs_php() {
        return not_found();
    }
    let sid = site.id;
    let actor = request.user.username.as_str().to_owned();
    let fields = request.form;
    let auto = fields.kind == "auto";
    let parsed = if auto {
        parse_lines(&fields, &site)
    } else {
        parse(&fields, site.framework)
            .map(|(task, schedule)| vec![(0, task, schedule)])
            .map_err(|error| (0, error))
    };
    let t = crate::i18n::from_request(&headers);
    let outcome = match parsed {
        Ok(tasks) => match add(&state, t, &actor, sid, &tasks).await? {
            None => return redirect(&format!("/sites/{sid}/cron")),
            Some(refused) => refused,
        },
        Err((line, reason)) => (
            "invalid",
            Some(t.cron_at(line, t.cron_reason(reason.to_string()))),
        ),
    };
    let form = Form {
        kind: fields.kind,
        script: fields.script,
        command: fields.command,
        args: fields.args,
        preset: fields.preset,
        schedule: fields.schedule,
        line: fields.line,
    };
    let mut cron = page_for(&state, &site, form).await?;
    cron.advanced = !auto;
    let mut page =
        SiteTemplate::new(&state, request.user, &headers, site, "cron", outcome.0).await?;
    page.detail = outcome.1;
    page.cron = Some(cron);
    render(&page)
}

/// Adds all of `tasks` or none: the answer is the error to show, if any.
async fn add(
    state: &AppState,
    t: &crate::i18n::Texts,
    actor: &str,
    sid: SiteId,
    tasks: &[Wanted],
) -> Result<Option<(&'static str, Option<String>)>, super::AppError> {
    // Everything that can be known beforehand is checked before the first save.
    for (line, task, _) in tasks {
        if !script_exists(state, sid, task).await {
            let reason = format!(
                "{} is not in the site's project folder; upload it first",
                task.target()
            );
            return Ok(Some(("invalid", Some(t.cron_at(*line, reason)))));
        }
    }
    let have = store::list(&state.pool, sid).await?.len();
    if (have + tasks.len()) as i64 > MAX_JOBS_PER_SITE {
        return Ok(Some(("cron_limit", None)));
    }
    for (_, task, schedule) in tasks {
        // The address of a request may carry a key in its query.
        let target = task.target().split('?').next().unwrap_or_default();
        let detail = format!("site {sid}: {} {} {target}", schedule.as_str(), task.kind());
        let created = store::create(&state.pool, sid, task, schedule).await;
        audit::record(state, actor, "cron.create", &detail, created.is_ok()).await;
        match created {
            Ok(_) => {}
            Err(DbError::LimitExceeded) => return Ok(Some(("cron_limit", None))),
            Err(DbError::Conflict) => return Ok(Some(("cron_inactive", None))),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(None)
}

#[derive(Deserialize)]
struct ToggleForm {
    #[serde(default)]
    enabled: String,
}

async fn toggle(
    State(state): State<AppState>,
    Path((id, job)): Path<(String, i64)>,
    request: Protected<ToggleForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let on = request.form.enabled == "yes";
    let result = store::set_enabled(&state.pool, site.id, job, on).await;
    let detail = format!(
        "site {} task {job} {}",
        site.id,
        if on { "on" } else { "off" }
    );
    audit::record(
        &state,
        request.user.username.as_str(),
        "cron.toggle",
        &detail,
        result.is_ok(),
    )
    .await;
    finish(site.id, result)
}

async fn delete(
    State(state): State<AppState>,
    Path((id, job)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let result = store::delete(&state.pool, site.id, job).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "cron.delete",
        &format!("site {} task {job}", site.id),
        result.is_ok(),
    )
    .await;
    finish(site.id, result)
}

async fn run(
    State(state): State<AppState>,
    Path((id, job)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let result = store::request_run(&state.pool, site.id, job).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "cron.run",
        &format!("site {} task {job}", site.id),
        result.is_ok(),
    )
    .await;
    finish(site.id, result)
}

fn finish(site: acpalius_core::validation::SiteId, result: Result<(), DbError>) -> Page {
    let back = format!("/sites/{site}/cron");
    match result {
        Ok(()) => redirect(&back),
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Conflict) => redirect(&format!("{back}?error=conflict")),
        Err(error) => Err(error.into()),
    }
}
