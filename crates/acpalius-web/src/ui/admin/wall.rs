//! The firewall's presets, switches and rule table, as typed fields. The
//! daemon writes the nft text.

use acpalius_core::admin::Protocol;
use acpalius_core::firewall_policy::{
    Action, FIREWALL_POLICY_SETTING, FirewallPolicy, IcmpMode, PortSpan, Preset, Rule, Source,
    Switches,
};
use acpalius_core::ipc::DaemonRequest;
use axum::extract::State;
use serde::Deserialize;

use super::{order, stored_settings};
use crate::auth::session::Protected;
use crate::state::AppState;
use crate::ui::{Page, redirect};

const PAGE: &str = "/admin/security/firewall";

fn invalid() -> Page {
    redirect(&format!("{PAGE}?error=invalid#firewall-policy"))
}

async fn send(
    state: &AppState,
    user: &crate::auth::session::CurrentUser,
    action: &str,
    detail: &str,
    policy: FirewallPolicy,
) -> Page {
    order(
        state,
        user,
        PAGE,
        action,
        detail,
        DaemonRequest::SetFirewallPolicy { policy },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct PolicyForm {
    /// `preset`, or `custom` for the switches below.
    mode: String,
    #[serde(default)]
    preset: String,
    #[serde(default)]
    icmp: String,
    #[serde(default)]
    icmp_rate_per_s: String,
    #[serde(default)]
    syn_protection: String,
    #[serde(default)]
    syn_rate_per_s: String,
    #[serde(default)]
    ssh_limit: String,
    #[serde(default)]
    ssh_per_minute: String,
    #[serde(default)]
    log_drops: String,
}

fn switches(form: &PolicyForm) -> Option<Switches> {
    Some(Switches {
        icmp: IcmpMode::parse(&form.icmp).ok()?,
        icmp_rate_per_s: form.icmp_rate_per_s.trim().parse().ok()?,
        syn_protection: form.syn_protection == "on",
        syn_rate_per_s: form.syn_rate_per_s.trim().parse().ok()?,
        ssh_limit: form.ssh_limit == "on",
        ssh_per_minute: form.ssh_per_minute.trim().parse().ok()?,
        log_drops: form.log_drops == "on",
    })
}

/// A preset, or switches of the administrator's own; the rules stay.
pub(super) async fn policy(State(state): State<AppState>, request: Protected<PolicyForm>) -> Page {
    let stored: FirewallPolicy = stored_settings(&state, FIREWALL_POLICY_SETTING).await;
    let rules = stored.rules().to_vec();
    let form = &request.form;
    let (policy, detail) = match form.mode.as_str() {
        "preset" => {
            let Ok(preset) = Preset::parse(&form.preset) else {
                return invalid();
            };
            (FirewallPolicy::preset(preset, rules), preset.as_str())
        }
        "custom" => {
            let Some(policy) = switches(form).and_then(|s| FirewallPolicy::custom(s, rules).ok())
            else {
                return invalid();
            };
            (policy, "custom")
        }
        _ => return invalid(),
    };
    send(&state, &request.user, "firewall.policy", detail, policy).await
}

#[derive(Deserialize)]
pub(super) struct RuleForm {
    action: String,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    ports: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    rate_per_minute: String,
    #[serde(default)]
    note: String,
}

fn rule(form: &RuleForm) -> Option<Rule> {
    fn text(value: &str) -> Option<&str> {
        let value = value.trim();
        (!value.is_empty()).then_some(value)
    }
    Some(Rule {
        action: Action::parse(&form.action).ok()?,
        protocol: Protocol::parse(&form.protocol).unwrap_or(Protocol::Tcp),
        ports: match text(&form.ports) {
            Some(ports) => Some(PortSpan::parse(ports).ok()?),
            None => None,
        },
        source: match text(&form.source) {
            Some(source) => Some(Source::parse(source).ok()?),
            None => None,
        },
        rate_per_minute: match text(&form.rate_per_minute) {
            Some(rate) => Some(rate.parse().ok()?),
            None => None,
        },
        note: form.note.trim().to_owned(),
    })
}

pub(super) async fn add_rule(State(state): State<AppState>, request: Protected<RuleForm>) -> Page {
    let stored: FirewallPolicy = stored_settings(&state, FIREWALL_POLICY_SETTING).await;
    let Some(rule) = rule(&request.form) else {
        return invalid();
    };
    let detail = format!(
        "{} {}",
        rule.action.as_str(),
        rule.ports.map_or_else(String::new, |p| p.to_string())
    );
    let mut rules = stored.rules().to_vec();
    rules.push(rule);
    let Ok(policy) = stored.with_rules(rules) else {
        return invalid();
    };
    send(
        &state,
        &request.user,
        "firewall.rule.add",
        detail.trim(),
        policy,
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct IndexForm {
    index: usize,
}

pub(super) async fn delete_rule(
    State(state): State<AppState>,
    request: Protected<IndexForm>,
) -> Page {
    let stored: FirewallPolicy = stored_settings(&state, FIREWALL_POLICY_SETTING).await;
    let mut rules = stored.rules().to_vec();
    if request.form.index >= rules.len() {
        return invalid();
    }
    rules.remove(request.form.index);
    let Ok(policy) = stored.with_rules(rules) else {
        return invalid();
    };
    send(
        &state,
        &request.user,
        "firewall.rule.delete",
        &request.form.index.to_string(),
        policy,
    )
    .await
}
