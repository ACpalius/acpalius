//! Admin Area → Move a server: sign in to the old server, confirm its key, see
//! its sites and move the chosen ones. The password stays in the form in the
//! browser and is sent with each step; nothing keeps it.

use std::collections::HashMap;
use std::time::Duration;

use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::migrate::{
    ImportAction, ImportState, MigrateJob, RemoteLogin, SourcePanel, SourceSite,
};
use acpalius_core::validation::DomainName;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

pub(super) const PAGE: &str = "/admin/migrate";
const ASK_WAIT: Duration = Duration::from_secs(45);
const SCAN_WAIT: Duration = Duration::from_secs(6 * 60);

page!("web/admin/migrate.html" MigrateTemplate {
    panels: [SourcePanel; 1],
    info: Option<ImportState>
});

page!("web/admin/migrate_step.html" StepTemplate {
    fingerprint: Option<String>,
    sites: Vec<SourceSite>,
    failed: bool
});

async fn ask(state: &AppState, action: ImportAction, wait: Duration) -> Option<ImportState> {
    let request = DaemonRequest::ServerImport { action };
    match ipc_client::request(&state.daemon_socket, request, wait).await {
        Some(DaemonResponse::ServerImport { state }) => Some(state),
        _ => None,
    }
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let info = ask(&state, ImportAction::Status, ASK_WAIT).await;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&MigrateTemplate::of(
        frame,
        "migrate",
        SourcePanel::ALL,
        info,
    ))
}

#[derive(Deserialize)]
pub(super) struct MoveForm {
    panel: String,
    host: String,
    port: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    fingerprint: String,
    /// The ticked sites, one `move:<domain>` field each.
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

impl MoveForm {
    fn job(&self) -> Option<MigrateJob> {
        let login = RemoteLogin::new(
            SourcePanel::parse(&self.panel).ok()?,
            self.host.trim(),
            self.port.trim().parse().ok()?,
            self.username.trim(),
            &self.password,
        )
        .ok()?;
        let mut domains: Vec<DomainName> = self
            .rest
            .keys()
            .filter_map(|key| DomainName::parse(key.strip_prefix("move:")?).ok())
            .collect();
        domains.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let job = MigrateJob {
            login,
            fingerprint: self.fingerprint.clone(),
            domains,
        };
        job.validate().ok()?;
        Some(job)
    }
}

async fn step(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    found: Option<ImportState>,
) -> Page {
    let frame = Frame::new(state, headers, user, &Outcome::default()).await;
    let failed = found.is_none();
    let found = found.unwrap_or_default();
    render(&StepTemplate::of(
        frame,
        "migrate",
        found.fingerprint,
        found.sites,
        failed,
    ))
}

pub(super) async fn fingerprint(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<MoveForm>,
) -> Page {
    let found = match request.form.port.trim().parse() {
        Ok(port) => {
            let host = request.form.host.trim().to_owned();
            ask(&state, ImportAction::Fingerprint { host, port }, ASK_WAIT).await
        }
        Err(_) => None,
    };
    step(&state, request.user, &headers, found).await
}

pub(super) async fn scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<MoveForm>,
) -> Page {
    let found = match request.form.job() {
        Some(job) => ask(&state, ImportAction::Scan { job }, SCAN_WAIT).await,
        None => None,
    };
    step(&state, request.user, &headers, found).await
}

pub(super) async fn start(State(state): State<AppState>, request: Protected<MoveForm>) -> Page {
    let Some(job) = request.form.job().filter(|job| !job.domains.is_empty()) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let from = job.login.host().to_owned();
    order(
        &state,
        &request.user,
        PAGE,
        "server.import",
        &from,
        DaemonRequest::ServerImport {
            action: ImportAction::Start { job },
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ticked_sites_are_read_from_the_form() {
        let body = format!(
            "panel=cloud_panel&host=203.0.113.5&port=22&username=root&password=a%26b\
             &fingerprint=SHA256%3A{}&move%3Aexample.com=on&_csrf=x",
            "a".repeat(43)
        );
        let form: MoveForm = serde_urlencoded::from_str(&body).expect("form");
        let job = form.job().expect("job");
        assert_eq!(job.login.password(), "a&b");
        assert_eq!(job.domains.len(), 1);
    }
}
