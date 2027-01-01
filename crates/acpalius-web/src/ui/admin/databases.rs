//! The database servers and how they are tuned. The databases of sites are
//! managed inside each site.

use acpalius_core::admin::{DbTool, ServiceRef};
use acpalius_core::db::config;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{DbEngine, Profile};
use acpalius_core::profile::{DbTuning, Hardware, recommended, tune};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::instance::{ControlForm, Row, rows, send_control};
use super::{Frame, Outcome, order, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected, reauthenticate};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

/// A performance profile with what it would set on this server.
struct Proposal {
    profile: Profile,
    tuning: DbTuning,
    recommended: bool,
    current: bool,
}

/// A login just made, to show on this response and never again.
struct MadeLogin {
    engine: &'static str,
    host: &'static str,
    user: String,
    password: String,
}

page!("web/admin/databases.html" DatabasesTemplate {
    engines: Option<Vec<Row>>,
    profiles: Vec<Proposal>,
    cores: u32,
    ram_mb: u64,
    manager: Option<crate::ui::ManagerLink>,
    tool: DbTool,
    made: Option<MadeLogin>
});

fn is_engine(service: ServiceRef) -> bool {
    matches!(service, ServiceRef::Mariadb | ServiceRef::Postgresql { .. })
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    show(&state, &headers, user, &outcome, None).await
}

async fn show(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    outcome: &Outcome,
    made: Option<MadeLogin>,
) -> Page {
    let frame = Frame::new(state, headers, user, outcome).await;
    let engines = rows(state, frame.t).await?.map(|mut rows| {
        rows.retain(|row| is_engine(row.detail.service));
        rows
    });
    let current = config::setting(&state.pool, "performance_profile")
        .await?
        .and_then(|name| Profile::parse(&name).ok());
    // Without the server's size there is nothing to compute from.
    let (mut profiles, mut cores, mut ram_mb) = (Vec::new(), 0, 0);
    if let Some(info) = frame.server.as_ref().map(|band| &band.info)
        && info.ram_mb > 0
    {
        let hardware = Hardware {
            ram_mb: info.ram_mb,
            ssd: info.ssd,
        };
        let both = state.installed.mariadb && state.installed.postgresql;
        let advised = recommended(hardware, info.cores);
        profiles = Profile::ALL
            .iter()
            .map(|&profile| Proposal {
                profile,
                tuning: tune(profile, hardware, both),
                recommended: profile == advised,
                current: current == Some(profile),
            })
            .collect();
        (cores, ram_mb) = (info.cores, info.ram_mb);
    }
    let manager = crate::ui::manager_base(state, headers, None).await?;
    let tool = manager.as_ref().map_or(DbTool::Adminer, |link| link.tool);
    render(&DatabasesTemplate::of(
        frame,
        "databases",
        engines,
        profiles,
        cores,
        ram_mb,
        manager,
        tool,
        made,
    ))
}

pub(super) async fn control(
    State(state): State<AppState>,
    request: Protected<ControlForm>,
) -> Page {
    send_control(&state, "/admin/databases", request).await
}

#[derive(Deserialize)]
pub(super) struct ProfileForm {
    profile: String,
}

pub(super) async fn apply_profile(
    State(state): State<AppState>,
    request: Protected<ProfileForm>,
) -> Page {
    let Ok(profile) = Profile::parse(&request.form.profile) else {
        return redirect("/admin/databases?error=invalid");
    };
    order(
        &state,
        &request.user,
        "/admin/databases",
        "database.profile",
        profile.as_str(),
        DaemonRequest::ApplyDbProfile { profile },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct ManagerForm {
    change: String,
    #[serde(default)]
    tool: String,
}

/// Turns the database manager on or off, with the program the administrator
/// chose. Only the administrator reaches this route; the daemon installs or
/// removes the manager and opens its port.
pub(super) async fn manager(
    State(state): State<AppState>,
    request: Protected<ManagerForm>,
) -> Page {
    let enabled = match request.form.change.as_str() {
        "enable" => true,
        "disable" => false,
        _ => return redirect("/admin/databases?error=invalid"),
    };
    let tool = if request.form.tool.is_empty() {
        DbTool::Adminer
    } else if let Some(tool) = DbTool::parse(&request.form.tool) {
        tool
    } else {
        return redirect("/admin/databases?error=invalid");
    };
    order(
        &state,
        &request.user,
        "/admin/databases",
        if enabled {
            "dbmanager.on"
        } else {
            "dbmanager.off"
        },
        tool.as_str(),
        DaemonRequest::SetDbManager { enabled, tool },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct AdminLoginForm {
    engine: String,
    /// The administrator's own.
    password: String,
    #[serde(default)]
    code: String,
}

/// Makes the administrator login of an engine and shows it once. It asks for
/// the administrator's own password again: it opens every database.
pub(super) async fn admin_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<AdminLoginForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let Ok(engine) = DbEngine::parse(&form.engine) else {
        return redirect("/admin/databases?error=invalid");
    };
    if !state.installed.has(engine) {
        return redirect("/admin/databases?error=not_installed");
    }
    if let Err(reason) = reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        return super::users::denied("/admin/databases", &reason);
    }
    let reply = ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::ResetDbAdmin { engine },
        std::time::Duration::from_secs(30),
    )
    .await;
    let outcome = Outcome::default();
    match reply {
        Some(DaemonResponse::DbAdminLogin {
            user: name,
            password,
        }) => {
            audit::record(
                &state,
                user.username.as_str(),
                "dbadmin.reset",
                engine.as_str(),
                true,
            )
            .await;
            let (host, _) = crate::services::address(engine);
            let made = MadeLogin {
                engine: if engine == DbEngine::Mariadb {
                    "MariaDB"
                } else {
                    "PostgreSQL"
                },
                host,
                user: name,
                password: password.expose().to_owned(),
            };
            show(&state, &headers, user, &outcome, Some(made)).await
        }
        _ => {
            audit::record(
                &state,
                user.username.as_str(),
                "dbadmin.reset",
                engine.as_str(),
                false,
            )
            .await;
            redirect("/admin/databases?error=daemon")
        }
    }
}

/// Asked by OpenResty for every request to the database manager's HTTPS port:
/// 204 for an administrator's session, 401 for anyone else. It only answers;
/// it changes nothing.
pub(super) async fn manager_auth(
    user: Result<CurrentUser, axum::response::Response>,
) -> axum::http::StatusCode {
    match user {
        Ok(user) if user.is_admin() => axum::http::StatusCode::NO_CONTENT,
        _ => axum::http::StatusCode::UNAUTHORIZED,
    }
}
