//! Tools → Clean up: what can go, and cleaning what was ticked. Which files
//! those are is the daemon's knowledge; this page only names kinds.

use std::time::Duration;

use acpalius_core::cleanup::{CleanupAction, CleanupKind, CleanupReport};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n::Texts;
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

/// Walking the log folders can take a moment.
const SCAN_WAIT: Duration = Duration::from_secs(60);
const RUN_WAIT: Duration = Duration::from_secs(180);

pub(super) struct Row {
    name: &'static str,
    title: &'static str,
    text: &'static str,
    size: String,
    bytes: u64,
    files: u64,
}

page!("web/admin/cleanup.html" CleanupTemplate {
    rows: Vec<Row>,
    freed: Option<String>
});

/// `1536` bytes as `1.5 KB`.
fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let (mut value, mut unit) = (bytes as f64, 0);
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

fn texts(t: &Texts, kind: CleanupKind) -> (&'static str, &'static str) {
    match kind {
        CleanupKind::Journal => (t.cleanup_journal, t.cleanup_journal_text),
        CleanupKind::Apt => (t.cleanup_apt, t.cleanup_apt_text),
        CleanupKind::Logs => (t.cleanup_logs, t.cleanup_logs_text),
        CleanupKind::Tmp => (t.cleanup_tmp, t.cleanup_tmp_text),
        CleanupKind::Crashes => (t.cleanup_crashes, t.cleanup_crashes_text),
        CleanupKind::Downloads => (t.cleanup_downloads, t.cleanup_downloads_text),
    }
}

fn rows(t: &Texts, report: &CleanupReport) -> Vec<Row> {
    report
        .entries
        .iter()
        .map(|entry| {
            let (title, text) = texts(t, entry.kind);
            Row {
                name: entry.kind.name(),
                title,
                text,
                size: bytes_text(entry.bytes),
                bytes: entry.bytes,
                files: entry.files,
            }
        })
        .collect()
}

async fn ask(state: &AppState, action: CleanupAction, wait: Duration) -> Option<CleanupReport> {
    let request = DaemonRequest::Cleanup { action };
    match ipc_client::request(&state.daemon_socket, request, wait).await {
        Some(DaemonResponse::Cleanup { report }) => Some(report),
        _ => None,
    }
}

async fn show(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    outcome: &Outcome,
    freed: Option<String>,
) -> Page {
    let t = crate::i18n::from_request(headers);
    let report = ask(state, CleanupAction::Scan, SCAN_WAIT).await;
    let rows = report.map_or_else(Vec::new, |report| rows(t, &report));
    let frame = Frame::new(state, headers, user, outcome).await;
    render(&CleanupTemplate::of(frame, "tools", rows, freed))
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    show(&state, &headers, user, &outcome, None).await
}

#[derive(Deserialize, Default)]
pub(super) struct CleanForm {
    #[serde(default)]
    journal: String,
    #[serde(default)]
    apt: String,
    #[serde(default)]
    logs: String,
    #[serde(default)]
    tmp: String,
    #[serde(default)]
    crashes: String,
    #[serde(default)]
    downloads: String,
}

impl CleanForm {
    fn chosen(&self) -> Vec<CleanupKind> {
        let ticked = |kind| match kind {
            CleanupKind::Journal => &self.journal,
            CleanupKind::Apt => &self.apt,
            CleanupKind::Logs => &self.logs,
            CleanupKind::Tmp => &self.tmp,
            CleanupKind::Crashes => &self.crashes,
            CleanupKind::Downloads => &self.downloads,
        };
        CleanupKind::ALL
            .into_iter()
            .filter(|kind| !ticked(*kind).is_empty())
            .collect()
    }
}

pub(super) async fn run(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<CleanForm>,
) -> Page {
    let kinds = request.form.chosen();
    if kinds.is_empty() {
        return redirect("/admin/cleanup?error=invalid");
    }
    let detail = kinds
        .iter()
        .map(|kind| kind.name())
        .collect::<Vec<_>>()
        .join(", ");
    let report = ask(&state, CleanupAction::Run(kinds), RUN_WAIT).await;
    let actor = request.user.username.as_str();
    let said = match &report {
        Some(report) => format!("{detail}: {}", bytes_text(report.total())),
        None => detail,
    };
    audit::record(&state, actor, "server.cleanup", &said, report.is_some()).await;
    let Some(report) = report else {
        return redirect("/admin/cleanup?error=daemon");
    };
    let freed = Some(bytes_text(report.total()));
    show(&state, &headers, request.user, &Outcome::default(), freed).await
}

#[cfg(test)]
mod tests {
    use super::bytes_text;

    #[test]
    fn sizes_are_written_for_people() {
        assert_eq!(bytes_text(0), "0 B");
        assert_eq!(bytes_text(1023), "1023 B");
        assert_eq!(bytes_text(1536), "1.5 KB");
        assert_eq!(bytes_text(5 << 30), "5.0 GB");
    }
}
