//! Tools → Updates: the panel itself, the services it relies on and the rest
//! of the operating system, each with its own check and button.

use std::time::Duration;

use acpalius_core::admin::{RunKind, UpdateAction, UpdateInfo};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::packages::{Component, PackageAction, PackageReport};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

#[path = "update_progress.rs"]
mod progress;

use progress::{Outcome as RunOutcome, Progress};

use super::runs::{Entry, history};
use super::{Frame, Outcome, order_within, page};
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render, set_newer_release};

pub(super) const PAGE: &str = "/admin/updates";
/// Asking for the newest release goes out to GitHub.
const ASK_WAIT: Duration = Duration::from_secs(45);
/// Longer than the daemon's own limit for asking the repositories.
const PACKAGE_WAIT: Duration = Duration::from_secs(250);

/// The changelog of the release the panel is, written into the program.
const CHANGELOG: &str = include_str!("../../../../../CHANGELOG.md");
/// Versions shown in the release notes.
const NOTES_SHOWN: usize = 12;

pub(super) struct NoteGroup {
    pub title: String,
    pub items: Vec<String>,
}

pub(super) struct Note {
    pub version: String,
    pub date: String,
    pub groups: Vec<NoteGroup>,
}

/// Drops `*word*` emphasis marks and keeps a lone `*` (as in `*.example.com`).
fn drop_emphasis(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*'
            && chars
                .get(i + 1)
                .is_some_and(|c| !c.is_whitespace() && *c != '*' && *c != '.')
        {
            let close =
                (i + 2..chars.len()).find(|&j| chars[j] == '*' && !chars[j - 1].is_whitespace());
            if let Some(j) = close {
                out.extend(&chars[i + 1..j]);
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn plain(text: &str) -> String {
    drop_emphasis(&text.replace("**", "").replace('`', ""))
        .trim()
        .to_owned()
}

/// The changelog as notes in one language: every entry has the English line
/// first and the Turkish one indented under it.
fn notes(text: &str, turkish: bool) -> Vec<Note> {
    let pick = |both: &str| -> String {
        let mut parts = both.split(" · ");
        let en = parts.next().unwrap_or_default();
        plain(if turkish {
            parts.next().unwrap_or(en)
        } else {
            en
        })
    };
    let mut found: Vec<Note> = Vec::new();
    let mut items: Vec<(String, String)> = Vec::new();
    let close = |found: &mut Vec<Note>, items: &mut Vec<(String, String)>| {
        if let Some(group) = found.last_mut().and_then(|note| note.groups.last_mut()) {
            group.items = items
                .drain(..)
                .map(|(en, tr)| if turkish && !tr.is_empty() { tr } else { en })
                .collect();
        }
        items.clear();
    };
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("## [") {
            close(&mut found, &mut items);
            let (version, rest) = head.split_once(']').unwrap_or((head, ""));
            found.push(Note {
                version: version.to_owned(),
                date: rest.trim_start_matches(" - ").trim().to_owned(),
                groups: Vec::new(),
            });
        } else if let Some(title) = line.strip_prefix("### ") {
            close(&mut found, &mut items);
            if let Some(note) = found.last_mut() {
                note.groups.push(NoteGroup {
                    title: pick(title),
                    items: Vec::new(),
                });
            }
        } else if let Some(entry) = line.strip_prefix("- ") {
            items.push((plain(entry), String::new()));
        } else if line.starts_with("  ")
            && !line.trim().is_empty()
            && let Some((_, tr)) = items.last_mut()
            && tr.is_empty()
        {
            *tr = plain(line);
        }
    }
    close(&mut found, &mut items);
    found.truncate(NOTES_SHOWN);
    found
}

page!("web/admin/updates.html" UpdatesTemplate {
    tab: &'static str,
    notes: Vec<Note>,
    info: Option<UpdateInfo>,
    progress: Option<Progress>,
    state_text: &'static str,
    level: &'static str,
    report: Option<PackageReport>,
    live: bool,
    started: bool,
    updates: Vec<Entry>,
    upgrades: Vec<Entry>
});

#[derive(Deserialize)]
pub(super) struct View {
    #[serde(default)]
    tab: String,
    #[serde(default)]
    check: String,
    #[serde(default)]
    started: String,
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(view): Query<View>,
    Query(outcome): Query<Outcome>,
) -> Page {
    let action = if view.check == "1" {
        UpdateAction::Check
    } else {
        UpdateAction::Status
    };
    // No answer while the update restarts the daemon: the page says so.
    let request = DaemonRequest::Update { action };
    let info = match ipc_client::request(&state.daemon_socket, request, ASK_WAIT).await {
        Some(DaemonResponse::Update { info }) => Some(info),
        _ => None,
    };
    if let Some(info) = info.as_ref().filter(|info| info.checked) {
        set_newer_release(info.latest.clone());
    }
    let request = DaemonRequest::Packages {
        action: PackageAction::Status,
    };
    let report = match ipc_client::request(&state.daemon_socket, request, PACKAGE_WAIT).await {
        Some(DaemonResponse::Packages { report }) => Some(report),
        _ => None,
    };
    let run = info
        .as_ref()
        // A finished run is in the history, not on the page.
        .filter(|info| info.running)
        .map(|info| progress::read(&info.log, info.running))
        .filter(|run| run.outcome != RunOutcome::Idle);
    let t = crate::i18n::from_request(&headers);
    let (state_text, level) = match run.as_ref().map(|run| run.outcome) {
        Some(RunOutcome::Running) => (t.update_running, "ok"),
        Some(RunOutcome::Done) => (t.update_done, "ok"),
        Some(RunOutcome::UpToDate) => (t.up_to_date, "ok"),
        Some(RunOutcome::RolledBack) => (t.update_rolled_back, "warn"),
        Some(RunOutcome::TimedOut) => (t.update_timed_out, "danger"),
        Some(RunOutcome::Failed) => (t.update_failed, "danger"),
        Some(RunOutcome::Idle) | None => ("", "ok"),
    };
    // Also while nothing answers: the update is restarting the daemon.
    let live = info.as_ref().is_none_or(|info| info.running)
        || report.as_ref().is_some_and(|report| report.running);
    let started = !view.started.is_empty() && !live;
    let tab = if view.tab == "packages" {
        "packages"
    } else {
        "panel"
    };
    let notes = notes(CHANGELOG, t.code_tag == "tr");
    let updates = history(&state, RunKind::Update).await;
    let upgrades = history(&state, RunKind::Packages).await;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&UpdatesTemplate::of(
        frame, "updates", tab, notes, info, run, state_text, level, report, live, started, updates,
        upgrades,
    ))
}

#[derive(Deserialize)]
pub(super) struct Nothing {}

pub(super) async fn panel(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    let order = DaemonRequest::Update {
        action: UpdateAction::Start,
    };
    let started = "/admin/updates?started=1";
    let user = &request.user;
    order_within(&state, user, started, "panel.update", "", order, ASK_WAIT).await
}

async fn packages_order(
    state: &AppState,
    user: &CurrentUser,
    action: PackageAction,
    what: &str,
) -> Page {
    let request = DaemonRequest::Packages { action };
    order_within(
        state,
        user,
        "/admin/updates?tab=packages",
        "packages.update",
        what,
        request,
        PACKAGE_WAIT,
    )
    .await
}

pub(super) async fn refresh(State(state): State<AppState>, request: Protected<Nothing>) -> Page {
    packages_order(&state, &request.user, PackageAction::Refresh, "refresh").await
}

#[derive(Deserialize)]
pub(super) struct UpgradeForm {
    component: String,
}

pub(super) async fn upgrade(
    State(state): State<AppState>,
    request: Protected<UpgradeForm>,
) -> Page {
    let Some(component) = Component::parse(&request.form.component) else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let action = PackageAction::Upgrade(component);
    packages_order(&state, &request.user, action, component.name()).await
}

pub(super) async fn install(
    State(state): State<AppState>,
    request: Protected<UpgradeForm>,
) -> Page {
    let Some(component) =
        Component::parse(&request.form.component).filter(|component| component.is_optional())
    else {
        return redirect(&format!("{PAGE}?error=invalid"));
    };
    let action = PackageAction::Install(component);
    packages_order(&state, &request.user, action, component.name()).await
}

#[cfg(test)]
mod notes_tests {
    use super::*;

    #[test]
    fn the_changelog_is_read_in_either_language() {
        let text = "## [1.0.1] - 2026-01-02\n\n### Fixed · Düzeltilenler\n\n- **Thing** works.\n  **Şey** çalışır.\n";
        let en = notes(text, false);
        assert_eq!(en[0].version, "1.0.1");
        assert_eq!(en[0].date, "2026-01-02");
        assert_eq!(en[0].groups[0].title, "Fixed");
        assert_eq!(en[0].groups[0].items, ["Thing works."]);
        let tr = notes(text, true);
        assert_eq!(tr[0].groups[0].title, "Düzeltilenler");
        assert_eq!(tr[0].groups[0].items, ["Şey çalışır."]);
        assert!(!notes(CHANGELOG, false).is_empty());
    }
}
