//! The Email tab of a site: Cloudflare Email Routing for its domain, in the
//! Cloudflare account of the person looking. Nothing is kept here; the daemon
//! reads every view from Cloudflare, and every rule is about an address of the
//! site's own domain (the daemon builds the matcher; no domain comes from here).

use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::dns::{CfId, DnsProblem};
use acpalius_core::email::{Action, ActionView, CatchAllInput, EmailRuleInput};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::validation::SiteId;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{Page, find_site, not_found, parse_site_id, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::i18n;
use crate::ipc_client;
use crate::state::AppState;

/// Cloudflare answers in a second or two; the daemon makes several calls.
const WAIT: Duration = Duration::from_secs(60);

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/email", get(tab))
        .route("/sites/{id}/email/routing", post(routing))
        .route("/sites/{id}/email/rule", post(save_rule))
        .route("/sites/{id}/email/rule/delete", post(delete_rule))
        .route("/sites/{id}/email/catch-all", post(catch_all))
        .route("/sites/{id}/email/destination", post(add_destination))
        .route(
            "/sites/{id}/email/destination/delete",
            post(delete_destination),
        )
}

pub(super) struct RuleRow {
    pub id: String,
    pub name: String,
    pub address: String,
    pub enabled: bool,
    /// `to` of a forward, `drop`, or empty for what the panel does not edit.
    pub target: String,
    pub editable: bool,
}

pub(super) struct DestinationRow {
    pub id: String,
    pub email: String,
    pub verified: bool,
}

/// What the rule form holds: empty for a new rule, a rule's values to change it.
pub(super) struct Edit {
    pub id: String,
    pub name: String,
    pub local: String,
    pub target: String,
    pub enabled: bool,
}

pub(super) struct EmailPage {
    /// `ok`, or the code of the problem that kept the view away.
    pub state: &'static str,
    pub zone: String,
    pub domain: String,
    pub enabled: bool,
    pub status: String,
    pub rules: Vec<RuleRow>,
    pub has_catch_all: bool,
    pub catch_all_enabled: bool,
    pub catch_all_target: String,
    pub destinations: Vec<DestinationRow>,
    /// The verified addresses a rule can send to.
    pub verified: Vec<String>,
    pub edit: Edit,
}

#[derive(Deserialize, Default)]
struct EmailQuery {
    #[serde(default)]
    error: String,
    #[serde(default)]
    edit: String,
}

fn target_of(action: &ActionView) -> String {
    match action {
        ActionView::Forward(to) => to.clone(),
        ActionView::Drop => "drop".to_owned(),
        ActionView::Other => String::new(),
    }
}

fn problem_state(code: &str) -> &'static str {
    DnsProblem::from_code(code).map_or("daemon", DnsProblem::code)
}

fn back(id: SiteId) -> String {
    format!("/sites/{id}/email")
}

async fn tab(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<EmailQuery>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let reply = ipc_client::request(
        &state.daemon_socket,
        DaemonRequest::EmailList {
            user_id: user.id,
            site_id: site.id,
        },
        WAIT,
    )
    .await;
    let mut email = EmailPage {
        state: "daemon",
        zone: String::new(),
        domain: site.domain.to_string(),
        enabled: false,
        status: String::new(),
        rules: Vec::new(),
        has_catch_all: false,
        catch_all_enabled: false,
        catch_all_target: String::new(),
        destinations: Vec::new(),
        verified: Vec::new(),
        edit: Edit {
            id: String::new(),
            name: String::new(),
            local: String::new(),
            target: String::new(),
            enabled: true,
        },
    };
    match reply {
        Some(DaemonResponse::Email { view }) => {
            email.state = "ok";
            email.zone = view.zone.name.clone();
            email.enabled = view.enabled;
            email.status = view.status.clone();
            email.rules = view
                .rules
                .iter()
                .map(|rule| RuleRow {
                    id: rule.id.to_string(),
                    name: rule.name.clone(),
                    address: format!("{}@{}", rule.local, site.domain),
                    enabled: rule.enabled,
                    target: target_of(&rule.action),
                    editable: rule.action.editable().is_some(),
                })
                .collect();
            if let Some(found) = view
                .rules
                .iter()
                .find(|rule| rule.id.as_str() == query.edit && rule.action.editable().is_some())
            {
                email.edit = Edit {
                    id: found.id.to_string(),
                    name: found.name.clone(),
                    local: found.local.clone(),
                    target: target_of(&found.action),
                    enabled: found.enabled,
                };
            }
            if let Some(all) = &view.catch_all {
                email.has_catch_all = true;
                email.catch_all_enabled = all.enabled;
                email.catch_all_target = target_of(&all.action);
            }
            email.verified = view
                .destinations
                .iter()
                .filter(|destination| destination.verified)
                .map(|destination| destination.email.clone())
                .collect();
            email.destinations = view
                .destinations
                .iter()
                .map(|destination| DestinationRow {
                    id: destination.id.to_string(),
                    email: destination.email.clone(),
                    verified: destination.verified,
                })
                .collect();
        }
        Some(DaemonResponse::Error {
            code: ErrorCode::Rejected,
            message,
        }) => email.state = problem_state(&message),
        _ => {}
    }
    let shown = if query.error.is_empty() && email.state != "ok" {
        email.state
    } else {
        &query.error
    };
    let error = i18n::from_request(&headers).error(shown);
    let mut page = SiteTemplate::new(&state, user, &headers, site, "email", "").await?;
    page.error = error;
    page.email = Some(email);
    render(&page)
}

/// Has the daemon carry out `request`, notes it, and goes back to the tab.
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

/// `drop`, or a destination address.
fn action_of(text: &str) -> Option<Action> {
    let text = text.trim().to_ascii_lowercase();
    if text == "drop" {
        Some(Action::Drop)
    } else {
        EmailAddress::parse(&text).ok().map(Action::Forward)
    }
}

#[derive(Deserialize)]
struct RoutingForm {
    #[serde(default)]
    enabled: String,
}

async fn routing(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RoutingForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let enabled = request.form.enabled == "yes";
    let action = if enabled {
        "email.routing_on"
    } else {
        "email.routing_off"
    };
    let change = DaemonRequest::EmailSetRouting {
        user_id: request.user.id,
        site_id,
        enabled,
    };
    order(&state, &request.user, site_id, action, "", change).await
}

#[derive(Deserialize)]
struct RuleForm {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    local: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    enabled: String,
}

async fn save_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RuleForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let form = &request.form;
    let rule_id = match form.id.as_str() {
        "" => Some(None),
        text => CfId::parse(text).ok().map(Some),
    };
    let rule = action_of(&form.to).and_then(|action| {
        EmailRuleInput::new(&form.name, &form.local, action, form.enabled == "yes").ok()
    });
    let (Some(rule), Some(rule_id)) = (rule, rule_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let detail = format!("rule {}", rule.local.as_str());
    let change = DaemonRequest::EmailRuleSave {
        user_id: request.user.id,
        site_id,
        rule_id,
        rule,
    };
    order(
        &state,
        &request.user,
        site_id,
        "email.rule_save",
        &detail,
        change,
    )
    .await
}

#[derive(Deserialize)]
struct RuleIdForm {
    rule_id: String,
}

async fn delete_rule(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<RuleIdForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(rule_id) = CfId::parse(&request.form.rule_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let detail = format!("rule {rule_id}");
    let change = DaemonRequest::EmailRuleDelete {
        user_id: request.user.id,
        site_id,
        rule_id,
    };
    order(
        &state,
        &request.user,
        site_id,
        "email.rule_delete",
        &detail,
        change,
    )
    .await
}

#[derive(Deserialize)]
struct CatchAllForm {
    #[serde(default)]
    to: String,
    #[serde(default)]
    enabled: String,
}

async fn catch_all(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<CatchAllForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Some(action) = action_of(&request.form.to) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let change = DaemonRequest::EmailCatchAll {
        user_id: request.user.id,
        site_id,
        catch_all: CatchAllInput {
            action,
            enabled: request.form.enabled == "yes",
        },
    };
    order(
        &state,
        &request.user,
        site_id,
        "email.catch_all",
        "",
        change,
    )
    .await
}

#[derive(Deserialize)]
struct AddressForm {
    #[serde(default)]
    email: String,
}

async fn add_destination(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<AddressForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(address) = EmailAddress::parse(&request.form.email.trim().to_ascii_lowercase()) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let detail = format!("destination {}", address.as_str());
    let change = DaemonRequest::EmailDestinationAdd {
        user_id: request.user.id,
        site_id,
        address,
    };
    order(
        &state,
        &request.user,
        site_id,
        "email.destination_add",
        &detail,
        change,
    )
    .await
}

#[derive(Deserialize)]
struct DestinationIdForm {
    destination_id: String,
}

async fn delete_destination(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: Protected<DestinationIdForm>,
) -> Page {
    let Some(site_id) = parse_site_id(&id) else {
        return not_found();
    };
    let Ok(destination_id) = CfId::parse(&request.form.destination_id) else {
        return redirect(&format!("{}?error=dns_invalid", back(site_id)));
    };
    let detail = format!("destination {destination_id}");
    let change = DaemonRequest::EmailDestinationDelete {
        user_id: request.user.id,
        site_id,
        destination_id,
    };
    order(
        &state,
        &request.user,
        site_id,
        "email.destination_delete",
        &detail,
        change,
    )
    .await
}
