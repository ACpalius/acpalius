//! The DNS tab of a site: the records of its domain in the Cloudflare account
//! of the person looking. Nothing is kept here; every view is read from
//! Cloudflare by the daemon, so there is no local copy to drift apart.

use std::time::Duration;

use acpalius_core::dns::{CfId, DnsProblem, DnsRecord, DnsRecordInput, DnsType};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::Site;
use acpalius_core::validation::SiteId;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Page, find_site, not_found, parse_site_id, redirect, render, server_ips};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n;
use crate::ipc_client;
use crate::state::AppState;

/// Cloudflare answers in a second or two; the daemon gives up after fifteen.
const WAIT: Duration = Duration::from_secs(40);

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/dns", get(tab))
        .route("/sites/{id}/dns/save", post(save))
        .route("/sites/{id}/dns/delete", post(delete))
        .route("/sites/{id}/dns/proxy", post(proxy))
}

/// One line of the table.
pub(super) struct Row {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub content: String,
    pub ttl: String,
    pub proxied: bool,
    pub priority: String,
    pub editable: bool,
    pub can_proxy: bool,
}

/// What the form holds: empty for a new record, a record's values to change it.
#[derive(Default)]
pub(super) struct Edit {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub content: String,
    pub ttl: String,
    pub proxied: bool,
    pub priority: String,
}

pub(super) struct DnsPage {
    /// `ok`, or the code of the problem that kept the records away.
    pub state: &'static str,
    pub zone: String,
    pub rows: Vec<Row>,
    pub points_here: bool,
    pub edit: Edit,
    /// The record types, and which one the form starts on.
    pub types: Vec<(&'static str, bool)>,
}

#[derive(Deserialize, Default)]
struct DnsQuery {
    #[serde(default)]
    error: String,
    #[serde(default)]
    edit: String,
}

fn ttl_text(ttl: u32) -> String {
    if ttl == 1 {
        "auto".to_owned()
    } else {
        ttl.to_string()
    }
}

fn relative(name: &str, site: &Site) -> String {
    if name == site.domain.as_str() {
        "@".to_owned()
    } else {
        name.strip_suffix(&format!(".{}", site.domain))
            .unwrap_or(name)
            .to_owned()
    }
}

fn row(record: &DnsRecord, site: &Site) -> Row {
    Row {
        id: record.id.to_string(),
        kind: record.kind.clone(),
        name: relative(&record.name, site),
        content: record.content.clone(),
        ttl: ttl_text(record.ttl),
        proxied: record.proxied,
        priority: record.priority.map(|p| p.to_string()).unwrap_or_default(),
        editable: record.editable(),
        can_proxy: DnsType::parse(&record.kind).is_some_and(DnsType::can_proxy),
    }
}

fn problem_state(code: &str) -> &'static str {
    DnsProblem::from_code(code).map_or("daemon", DnsProblem::code)
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<DnsQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let user_id = user.id;
    let reply = ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::DnsList {
            user_id,
            site_id: site.id,
        },
        WAIT,
    )
    .await;
    let mut dns = DnsPage {
        state: "daemon",
        zone: String::new(),
        rows: Vec::new(),
        points_here: false,
        edit: Edit {
            kind: "A".into(),
            ttl: "1".into(),
            ..Edit::default()
        },
        types: Vec::new(),
    };
    match reply {
        Some(DaemonResponse::Dns { view }) => {
            dns.state = "ok";
            dns.zone = view.zone.name.clone();
            let ips = server_ips(&state).await?;
            dns.points_here = view.records.iter().any(|r| {
                matches!(r.kind.as_str(), "A" | "AAAA")
                    && r.name == site.domain.as_str()
                    && ips.contains(&r.content)
            });
            if let Some(found) = view.records.iter().find(|r| r.id.as_str() == query.edit)
                && found.editable()
            {
                let shown = row(found, &site);
                dns.edit = Edit {
                    id: shown.id,
                    kind: shown.kind,
                    name: shown.name,
                    content: shown.content,
                    ttl: if found.ttl == 1 {
                        "1".into()
                    } else {
                        found.ttl.to_string()
                    },
                    proxied: shown.proxied,
                    priority: shown.priority,
                };
            }
            dns.rows = view.records.iter().map(|r| row(r, &site)).collect();
        }
        Some(DaemonResponse::Error {
            code: ErrorCode::Rejected,
            message,
        }) => dns.state = problem_state(&message),
        _ => {}
    }
    dns.types = DnsType::ALL
        .map(|kind| (kind.as_str(), kind.as_str() == dns.edit.kind))
        .to_vec();
    let shown = if query.error.is_empty() && dns.state != "ok" {
        dns.state
    } else {
        &query.error
    };
    let error = i18n::from_request(&headers).error(shown);
    let mut page = SiteTemplate::new(&state, user, &headers, site, "dns", "").await?;
    page.error = error;
    page.dns = Some(dns);
    render(&page)
}

fn back(id: SiteId) -> String {
    format!("/sites/{id}/dns")
}

async fn order(
    state: &AppState,
    user: &CurrentUser,
    id: SiteId,
    action: &str,
    detail: &str,
    request: DaemonRequest,
) -> Page {
    let reply = ipc_client::request(&state.daemon_socket, request, WAIT).await;
    let failure = match reply {
        Some(DaemonResponse::Done) => None,
        Some(DaemonResponse::Error {
            code: ErrorCode::Rejected,
            message,
        }) => Some(problem_state(&message)),
        Some(DaemonResponse::Error {
            code: ErrorCode::NotFound,
            ..
        }) => Some("gone"),
        _ => Some("daemon"),
    };
    audit::record(
        state,
        user.username.as_str(),
        action,
        &format!("site {id} {detail}"),
        failure.is_none(),
    )
    .await;
    match failure {
        None => redirect(&back(id)),
        Some(code) => redirect(&format!("{}?error={code}", back(id))),
    }
}

#[derive(Deserialize)]
struct SaveForm {
    #[serde(default)]
    id: String,
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    ttl: String,
    #[serde(default)]
    proxied: String,
    #[serde(default)]
    priority: String,
}

async fn save(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<SaveForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let form = &request.form;
    let ttl = if form.ttl.trim().is_empty() || form.ttl.trim() == "auto" {
        Some(1)
    } else {
        form.ttl.trim().parse::<u32>().ok()
    };
    let priority = match form.priority.trim() {
        "" => Some(None),
        text => text.parse::<u16>().ok().map(Some),
    };
    let record_id = match form.id.as_str() {
        "" => Some(None),
        text => CfId::parse(text).ok().map(Some),
    };
    let record =
        DnsType::parse(&form.kind)
            .zip(ttl)
            .zip(priority)
            .and_then(|((kind, ttl), priority)| {
                DnsRecordInput::new(
                    &site.domain,
                    kind,
                    &form.name,
                    &form.content,
                    ttl,
                    form.proxied == "yes",
                    priority,
                )
                .ok()
            });
    let (Some(record), Some(record_id)) = (record, record_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site.id)));
    };
    let detail = format!("{} {}", record.kind.as_str(), record.name);
    let change = DaemonRequest::DnsSave {
        user_id: request.user.id,
        site_id: site.id,
        record_id,
        record,
    };
    order(&state, &request.user, site.id, "dns.save", &detail, change).await
}

#[derive(Deserialize)]
struct RecordForm {
    record_id: String,
    #[serde(default)]
    proxied: String,
}

async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RecordForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(record_id) = CfId::parse(&request.form.record_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let detail = format!("record {record_id}");
    let change = DaemonRequest::DnsDelete {
        user_id: request.user.id,
        site_id,
        record_id,
    };
    order(
        &state,
        &request.user,
        site_id,
        "dns.delete",
        &detail,
        change,
    )
    .await
}

async fn proxy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RecordForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(record_id) = CfId::parse(&request.form.record_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let proxied = request.form.proxied == "yes";
    let detail = format!("record {record_id} proxied {proxied}");
    let change = DaemonRequest::DnsProxy {
        user_id: request.user.id,
        site_id,
        record_id,
        proxied,
    };
    order(&state, &request.user, site_id, "dns.proxy", &detail, change).await
}
