//! Admin Area → Move a server: sign in to the old server, confirm its key, see
//! its sites and move the chosen ones. The password stays in the form in the
//! browser and is sent with each step; nothing keeps it.

use std::collections::HashMap;
use std::time::Duration;

use acpalius_core::admin::RunKind;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::migrate::{
    FtpSite, ImportAction, ImportState, MigrateJob, RemoteLogin, SourceKind, SourcePanel,
    is_source_database,
};
use acpalius_core::validation::DomainName;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::runs::{Entry, history};
use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, render};

pub(super) const PAGE: &str = "/admin/migrate";
const ASK_WAIT: Duration = Duration::from_secs(45);

page!("web/admin/migrate.html" MigrateTemplate {
    panels: [SourcePanel; 4],
    info: Option<ImportState>,
    refused: bool,
    runs: Vec<Entry>
});

page!("web/admin/migrate_progress.html" ProgressTemplate {
    info: Option<ImportState>,
    refused: bool
});

page!("web/admin/migrate_step.html" StepTemplate {
    fingerprint: Option<String>,
    reason: Option<String>
});

page!("web/admin/migrate_scan.html" ScanTemplate {
    info: ImportState,
    reason: Option<String>
});

/// The daemon's answer, or what it said was wrong (empty when it said nothing).
async fn call(
    state: &AppState,
    action: ImportAction,
    wait: Duration,
) -> Result<ImportState, String> {
    let request = DaemonRequest::ServerImport { action };
    match ipc_client::request(&state.daemon_socket, request, wait).await {
        Some(DaemonResponse::ServerImport { state }) => Ok(state),
        Some(DaemonResponse::Error { message, .. }) => Err(message),
        _ => Err(String::new()),
    }
}

async fn ask(state: &AppState, action: ImportAction, wait: Duration) -> Option<ImportState> {
    call(state, action, wait).await.ok()
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    // A finished move is in the history, not on the page.
    let info = ask(&state, ImportAction::Status, ASK_WAIT)
        .await
        .filter(|info| info.running);
    let runs = history(&state, RunKind::Move).await;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&MigrateTemplate::of(
        frame,
        "tools",
        SourcePanel::ALL,
        info,
        false,
        runs,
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
    // Only for FTP: the site is named here, not found on the old server.
    #[serde(default)]
    ftp_domain: String,
    #[serde(default)]
    ftp_folder: String,
    #[serde(default)]
    ftp_kind: String,
    /// Ticked to accept an unchecked certificate or plain FTP.
    #[serde(default)]
    ftp_insecure: String,
    /// The ticked sites, one `move:<domain>` field each.
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

impl MoveForm {
    fn job(&self) -> Option<MigrateJob> {
        let panel = SourcePanel::parse(&self.panel).ok()?;
        let login = RemoteLogin::new(
            panel,
            self.host.trim(),
            self.port.trim().parse().ok()?,
            self.username.trim(),
            &self.password,
        )
        .ok()?;
        // "Retry" names one site; otherwise it is the ticked ones.
        let mut domains: Vec<DomainName> = match self.rest.get("only") {
            _ if panel == SourcePanel::Ftp => DomainName::parse(self.ftp_domain.trim())
                .ok()
                .into_iter()
                .collect(),
            Some(domain) => DomainName::parse(domain).ok().into_iter().collect(),
            None => self
                .rest
                .keys()
                .filter_map(|key| DomainName::parse(key.strip_prefix("move:")?).ok())
                .collect(),
        };
        domains.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        // One box per site, holding any number of names.
        let databases = self
            .rest
            .iter()
            .filter_map(|(key, names)| {
                let domain = DomainName::parse(key.strip_prefix("db:")?).ok()?;
                Some((domain, names))
            })
            .flat_map(|(domain, names)| {
                names
                    .split([' ', ','])
                    .filter(|name| is_source_database(name))
                    .map(move |name| (domain.clone(), name.to_owned()))
            })
            .collect();
        let ftp = (panel == SourcePanel::Ftp).then(|| {
            let folder = self.ftp_folder.trim();
            let kind = match self.ftp_kind.as_str() {
                "wordpress" => SourceKind::Wordpress,
                "laravel" => SourceKind::Laravel,
                "symfony" => SourceKind::Symfony,
                "static" => SourceKind::Static,
                _ => SourceKind::Php,
            };
            FtpSite {
                folder: if folder.starts_with('/') {
                    folder.to_owned()
                } else {
                    format!("/{folder}")
                },
                kind,
                insecure: self.ftp_insecure == "yes",
            }
        });
        let job = MigrateJob {
            login,
            fingerprint: self.fingerprint.clone(),
            domains,
            databases,
            ftp,
        };
        job.validate().ok()?;
        Some(job)
    }
}

async fn step(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    found: Result<ImportState, String>,
) -> Page {
    let frame = Frame::new(state, headers, user, &Outcome::default()).await;
    let (found, reason) = match found {
        Ok(found) => (found, None),
        Err(reason) => (ImportState::default(), Some(reason)),
    };
    render(&StepTemplate::of(frame, "tools", found.fingerprint, reason))
}

pub(super) async fn fingerprint(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<MoveForm>,
) -> Page {
    let found = match request.form.port.trim().parse() {
        Ok(port) => {
            let host = request.form.host.trim().to_owned();
            let panel = SourcePanel::parse(&request.form.panel).unwrap_or_default();
            call(
                &state,
                ImportAction::Fingerprint { host, port, panel },
                ASK_WAIT,
            )
            .await
        }
        Err(_) => Err("the port is not a number".to_owned()),
    };
    step(&state, request.user, &headers, found).await
}

/// The reading of the old server, as a piece that asks again every second until
/// it is over.
async fn scan_view(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    found: Result<ImportState, String>,
) -> Page {
    let frame = Frame::new(state, headers, user, &Outcome::default()).await;
    let (info, reason) = match found {
        Ok(info) => (info, None),
        Err(reason) => (ImportState::default(), Some(reason)),
    };
    render(&ScanTemplate::of(frame, "tools", info, reason))
}

pub(super) async fn scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<MoveForm>,
) -> Page {
    let Some(job) = request.form.job() else {
        let reason = "the address, port, user or password is not valid".to_owned();
        return scan_view(&state, request.user, &headers, Err(reason)).await;
    };
    let started = call(&state, ImportAction::Scan { job }, ASK_WAIT).await;
    // The reading itself is not waited for: the log is read while it runs.
    let found = match started {
        Ok(_) => call(&state, ImportAction::ScanStatus, ASK_WAIT).await,
        // Refused because a reading already runs: show that one, not a bare no.
        Err(reason) => match call(&state, ImportAction::ScanStatus, ASK_WAIT).await {
            Ok(running) if running.scanning => Ok(running),
            _ => Err(reason),
        },
    };
    scan_view(&state, request.user, &headers, found).await
}

pub(super) async fn scan_status(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Page {
    let found = call(&state, ImportAction::ScanStatus, ASK_WAIT).await;
    scan_view(&state, user, &headers, found).await
}

async fn show(state: &AppState, user: CurrentUser, headers: &HeaderMap, refused: bool) -> Page {
    let info = ask(state, ImportAction::Status, ASK_WAIT).await;
    let frame = Frame::new(state, headers, user, &Outcome::default()).await;
    render(&ProgressTemplate::of(frame, "tools", info, refused))
}

pub(super) async fn progress(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Page {
    show(&state, user, &headers, false).await
}

/// Sends an order and answers with how things stand. The page is not loaded
/// again: the login stays in the form for another go.
async fn told(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    action: &str,
    detail: &str,
    order: ImportAction,
) -> Page {
    let request = DaemonRequest::ServerImport { action: order };
    let reply = ipc_client::request(&state.daemon_socket, request, ASK_WAIT).await;
    let done = matches!(reply, Some(DaemonResponse::Done));
    audit::record(state, user.username.as_str(), action, detail, done).await;
    show(state, user, headers, !done).await
}

pub(super) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<MoveForm>,
) -> Page {
    let Some(job) = request.form.job().filter(|job| !job.domains.is_empty()) else {
        return show(&state, request.user, &headers, true).await;
    };
    let from = job.login.host().to_owned();
    let order = ImportAction::Start { job };
    told(
        &state,
        request.user,
        &headers,
        "server.import",
        &from,
        order,
    )
    .await
}

/// Skipping and cancelling need nothing but the token.
#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn skip(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<Nothing>,
) -> Page {
    let action = "server.import.skip";
    told(
        &state,
        request.user,
        &headers,
        action,
        "",
        ImportAction::Skip,
    )
    .await
}

pub(super) async fn cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<Nothing>,
) -> Page {
    let action = "server.import.cancel";
    let order = ImportAction::Cancel;
    told(&state, request.user, &headers, action, "", order).await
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
