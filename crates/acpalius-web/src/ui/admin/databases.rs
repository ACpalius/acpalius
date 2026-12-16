//! The database servers and how they are tuned. The databases of sites are
//! managed inside each site.

use acpalius_core::admin::ServiceRef;
use acpalius_core::db::config;
use acpalius_core::ipc::DaemonRequest;
use acpalius_core::models::Profile;
use acpalius_core::profile::{DbTuning, Hardware, recommended, tune};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::instance::{ControlForm, Row, rows, send_control};
use super::{Frame, Outcome, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

/// A performance profile with what it would set on this server.
struct Proposal {
    profile: Profile,
    tuning: DbTuning,
    recommended: bool,
    current: bool,
}

page!("web/admin/databases.html" DatabasesTemplate {
    engines: Option<Vec<Row>>,
    profiles: Vec<Proposal>,
    cores: u32,
    ram_mb: u64,
    manager: Option<String>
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
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let engines = rows(&state, frame.t).await?.map(|mut rows| {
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
    let manager = crate::ui::manager_base(&state, &headers).await?;
    render(&DatabasesTemplate::of(
        frame,
        "databases",
        engines,
        profiles,
        cores,
        ram_mb,
        manager,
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
}

/// Turns the database manager on or off. Only the administrator reaches this
/// route; the daemon installs or removes the manager and opens its port.
pub(super) async fn manager(
    State(state): State<AppState>,
    request: Protected<ManagerForm>,
) -> Page {
    let enabled = match request.form.change.as_str() {
        "enable" => true,
        "disable" => false,
        _ => return redirect("/admin/databases?error=invalid"),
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
        "",
        DaemonRequest::SetDbManager { enabled },
    )
    .await
}
