//! Services of the server and what runs on it.

use std::collections::BTreeSet;

use acpalius_core::admin::{ServiceAction, ServiceDetail, ServiceRef};
use acpalius_core::db::panel;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::metrics::Process;
use acpalius_core::models::Site;
use askama::Template;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, ask, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::error::AppError;
use crate::i18n::{self, Texts};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

/// A service with what the table writes about it.
pub(super) struct Row {
    pub detail: ServiceDetail,
    pub name: String,
    pub code: String,
    pub memory: String,
    pub uptime: String,
}

fn name_of(service: ServiceRef, sites: &[Site]) -> String {
    let site = |id| sites.iter().find(|site| site.id == id);
    match service {
        ServiceRef::Openresty => "OpenResty".into(),
        ServiceRef::Daemon => "acpalius-daemon".into(),
        ServiceRef::Web => "acpalius-web".into(),
        ServiceRef::Mariadb => "MariaDB".into(),
        ServiceRef::Postgresql { version } => format!("PostgreSQL {version}"),
        ServiceRef::PhpFpm { site_id } => match site(site_id) {
            Some(found) => format!(
                "PHP {} FPM · {}",
                found.php_version.as_str(),
                found.domain.as_str()
            ),
            None => "PHP-FPM".into(),
        },
        ServiceRef::Redis { site_id } => match site(site_id) {
            Some(found) => format!("Redis · {}", found.domain.as_str()),
            None => "Redis".into(),
        },
        ServiceRef::Varnish => "Varnish".into(),
        ServiceRef::Crowdsec => "CrowdSec".into(),
        ServiceRef::PureFtpd => "Pure-FTPd".into(),
    }
}

/// `None` while the daemon does not answer.
pub(super) async fn rows(state: &AppState, t: &Texts) -> Result<Option<Vec<Row>>, AppError> {
    let Some(DaemonResponse::Services { services }) = ask(state, DaemonRequest::Services).await
    else {
        return Ok(None);
    };
    let sites = panel::list_sites(&state.pool).await?;
    Ok(Some(
        services
            .into_iter()
            .map(|detail| Row {
                name: name_of(detail.service, &sites),
                code: detail.service.code(),
                memory: detail
                    .memory_mb
                    .map_or_else(|| "–".into(), |mb| format!("{mb} MB")),
                uptime: detail.uptime_secs.map_or_else(
                    || "–".into(),
                    |seconds| crate::ui::dashboard::uptime(t, seconds),
                ),
                detail,
            })
            .collect(),
    ))
}

/// Which processes are listed.
fn wanted(filter: &str, user: &str, site_users: &BTreeSet<String>) -> bool {
    let site = site_users.contains(user);
    match filter {
        "sites" => site,
        "system" => !site,
        _ => true,
    }
}

fn filter_name(filter: &str) -> &'static str {
    match filter {
        "sites" => "sites",
        "system" => "system",
        _ => "all",
    }
}

async fn listed(state: &AppState, filter: &str) -> Option<Vec<Process>> {
    match ask(state, DaemonRequest::Processes).await? {
        DaemonResponse::Processes { mut processes } => {
            let site_users: BTreeSet<String> = panel::list_sites(&state.pool)
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "cannot tell which processes are sites'");
                    Vec::new()
                })
                .into_iter()
                .map(|site| site.site_user.as_str().to_owned())
                .collect();
            processes.retain(|process| wanted(filter, &process.user, &site_users));
            Some(processes)
        }
        _ => None,
    }
}

page!("web/admin/instance.html" InstanceTemplate {
    services: Option<Vec<Row>>,
    processes: Option<Vec<Process>>,
    filter: &'static str
});

/// The process table alone, which the page refreshes.
#[derive(Template)]
#[template(path = "web/admin/processes.html")]
struct ProcessesTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    processes: Option<Vec<Process>>,
    filter: &'static str,
}

#[derive(Deserialize)]
pub(super) struct View {
    #[serde(default)]
    filter: String,
    #[serde(flatten)]
    outcome: Outcome,
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(view): Query<View>,
) -> Page {
    let filter = filter_name(&view.filter);
    let frame = Frame::new(&state, &headers, user, &view.outcome).await;
    let services = rows(&state, frame.t).await?;
    let processes = listed(&state, filter).await;
    render(&InstanceTemplate::of(
        frame, "instance", services, processes, filter,
    ))
}

pub(super) async fn processes(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(view): Query<View>,
) -> Page {
    let filter = filter_name(&view.filter);
    render(&ProcessesTemplate {
        t: i18n::from_request(&headers),
        csrf: Some(user.csrf),
        processes: listed(&state, filter).await,
        filter,
    })
}

#[derive(Deserialize)]
pub(super) struct ControlForm {
    service: String,
    action: String,
}

/// Sends a service form to the daemon and goes back to `page`.
pub(super) async fn send_control(
    state: &AppState,
    page: &str,
    request: Protected<ControlForm>,
) -> Page {
    let (Ok(service), Ok(action)) = (
        ServiceRef::parse(&request.form.service),
        ServiceAction::parse(&request.form.action),
    ) else {
        return redirect(&format!("{page}?error=invalid"));
    };
    let note = format!("service.{}", action.as_str());
    let order_it = DaemonRequest::ControlService { service, action };
    order(state, &request.user, page, &note, &service.code(), order_it).await
}

pub(super) async fn control(
    State(state): State<AppState>,
    request: Protected<ControlForm>,
) -> Page {
    send_control(&state, "/admin/instance", request).await
}

#[derive(Deserialize)]
pub(super) struct SignalForm {
    pid: u32,
    started: u64,
    #[serde(default)]
    command: String,
}

pub(super) async fn signal(State(state): State<AppState>, request: Protected<SignalForm>) -> Page {
    let SignalForm {
        pid,
        started,
        command,
    } = request.form;
    order(
        &state,
        &request.user,
        "/admin/instance",
        "process.terminate",
        &format!("{pid} {command}"),
        DaemonRequest::SignalProcess { pid, started },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct RebootForm {
    mode: String,
}

/// Restarts the server: `graceful` stops everything in order, `hard` does not.
pub(super) async fn reboot(State(state): State<AppState>, request: Protected<RebootForm>) -> Page {
    let hard = match request.form.mode.as_str() {
        "graceful" => false,
        "hard" => true,
        _ => return redirect("/admin/instance?error=invalid"),
    };
    let mode = request.form.mode.clone();
    order(
        &state,
        &request.user,
        "/admin/instance",
        "server.reboot",
        &mode,
        DaemonRequest::Reboot { hard },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_processes_and_system_processes_are_told_apart() {
        let sites = BTreeSet::from(["cayci".to_owned()]);
        for (filter, user, listed) in [
            ("sites", "cayci", true),
            ("sites", "root", false),
            ("sites", "site_1", false),
            ("system", "root", true),
            ("system", "cayci", false),
            ("all", "cayci", true),
        ] {
            assert_eq!(wanted(filter, user, &sites), listed, "{filter} {user}");
        }
    }
}
