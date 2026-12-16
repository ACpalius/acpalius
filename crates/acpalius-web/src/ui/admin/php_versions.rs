//! Whole PHP branches: install one, switch it on or off, remove it. Installing
//! and removing take minutes, so the page queues the work in `state.db` and
//! the daemon does it; the panel only names a branch from the fixed list.

use acpalius_core::db::php_versions as store;
use acpalius_core::models::{JobStatus, PhpTaskAction, PhpVersion};
use acpalius_core::php_versions::Queued;
use axum::extract::State;
use serde::Deserialize;

use super::php::PAGE;
use crate::audit;
use crate::auth::session::Protected;
use crate::error::AppError;
use crate::state::AppState;
use crate::ui::{Page, redirect};

/// Tasks the list shows.
const SHOWN: u32 = 6;

/// One branch in the list.
pub(super) struct Row {
    pub version: PhpVersion,
    pub installed: bool,
    pub active: bool,
    pub sites: i64,
    /// Still gets security fixes upstream.
    pub supported: bool,
}

/// One line of the recent tasks.
pub(super) struct Line {
    pub version: PhpVersion,
    pub remove: bool,
    pub status: &'static str,
    pub message: String,
    pub when: String,
}

pub(super) struct Versions {
    pub rows: Vec<Row>,
    pub lines: Vec<Line>,
    /// A task waits or runs, so the page keeps asking.
    pub open: bool,
}

pub(super) async fn load(state: &AppState) -> Result<Versions, AppError> {
    let installed = state.php_installed().await;
    let off = store::inactive(&state.pool).await?;
    let mut rows = Vec::new();
    for version in PhpVersion::ALL {
        rows.push(Row {
            version: *version,
            installed: installed.contains(version),
            active: !off.contains(version),
            sites: store::sites_using(&state.pool, *version).await?,
            supported: version.supported(),
        });
    }
    let tasks = store::recent(&state.pool, SHOWN).await?;
    let open = tasks.iter().any(acpalius_core::php_versions::PhpTask::open);
    let lines = tasks
        .into_iter()
        .map(|task| Line {
            version: task.version,
            remove: task.action == PhpTaskAction::Remove,
            status: match task.status {
                JobStatus::Pending => "pending",
                JobStatus::Running => "running",
                JobStatus::Done => "done",
                JobStatus::Failed => "failed",
            },
            message: task.message,
            when: task.created_at,
        })
        .collect();
    Ok(Versions { rows, lines, open })
}

#[derive(Deserialize)]
pub(super) struct VersionForm {
    version: String,
}

#[derive(Deserialize)]
pub(super) struct ActiveForm {
    version: String,
    active: bool,
}

fn back(code: &str) -> String {
    format!("{PAGE}?error={code}")
}

async fn queue(state: &AppState, request: &Protected<VersionForm>, action: PhpTaskAction) -> Page {
    let Ok(version) = PhpVersion::parse(&request.form.version) else {
        return redirect(&back("invalid"));
    };
    let installed = state.php_installed().await.contains(&version);
    // Installing what is there, or removing what is not, is a mistake.
    if installed == (action == PhpTaskAction::Install) {
        return redirect(&back("invalid"));
    }
    let queued = store::queue(&state.pool, version, action).await?;
    audit::record(
        state,
        request.user.username.as_str(),
        match action {
            PhpTaskAction::Install => "php.install",
            PhpTaskAction::Remove => "php.remove",
        },
        version.as_str(),
        matches!(queued, Queued::Task(_)),
    )
    .await;
    match queued {
        Queued::Task(_) => redirect(&format!("{PAGE}?done=1")),
        Queued::Busy => redirect(&back("php_busy")),
        Queued::InUse => redirect(&back("php_in_use")),
    }
}

pub(super) async fn install(
    State(state): State<AppState>,
    request: Protected<VersionForm>,
) -> Page {
    queue(&state, &request, PhpTaskAction::Install).await
}

pub(super) async fn remove(State(state): State<AppState>, request: Protected<VersionForm>) -> Page {
    queue(&state, &request, PhpTaskAction::Remove).await
}

pub(super) async fn set_active(
    State(state): State<AppState>,
    request: Protected<ActiveForm>,
) -> Page {
    let Ok(version) = PhpVersion::parse(&request.form.version) else {
        return redirect(&back("invalid"));
    };
    if !state.php_installed().await.contains(&version) {
        return redirect(&back("invalid"));
    }
    let done = store::set_active(&state.pool, version, request.form.active).await?;
    audit::record(
        &state,
        request.user.username.as_str(),
        if request.form.active {
            "php.on"
        } else {
            "php.off"
        },
        version.as_str(),
        done,
    )
    .await;
    if done {
        redirect(&format!("{PAGE}?done=1"))
    } else {
        redirect(&back("php_in_use"))
    }
}
