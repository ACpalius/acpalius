//! CrowdSec's fine configuration as typed fields. The daemon writes the YAML.

use acpalius_core::crowdsec_policy::{Collection, CrowdsecSettings, ManualBan};
use acpalius_core::firewall_policy::Source;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use axum::extract::State;
use serde::Deserialize;

use super::{ask, order};
use crate::auth::session::Protected;
use crate::state::AppState;
use crate::ui::{Page, redirect};

const PAGE: &str = "/admin/security/crowdsec";

fn invalid() -> Page {
    redirect(&format!("{PAGE}?error=invalid"))
}

#[derive(Deserialize)]
pub(super) struct SettingsForm {
    ban_hours: String,
    #[serde(default)]
    watch_ssh: String,
    #[serde(default)]
    watch_web: String,
    #[serde(default)]
    col_linux: String,
    #[serde(default)]
    col_sshd: String,
    #[serde(default)]
    col_nginx: String,
    #[serde(default)]
    col_base_http: String,
    #[serde(default)]
    col_http_cve: String,
    #[serde(default)]
    col_good_actors: String,
    #[serde(default)]
    whitelist: String,
}

/// One network per line or separated by commas.
fn networks(text: &str) -> Option<Vec<Source>> {
    text.split([',', '\n', ' ', '\r', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| Source::parse(part).ok())
        .collect()
}

fn settings(form: &SettingsForm) -> Option<CrowdsecSettings> {
    let picked = [
        (&form.col_linux, Collection::Linux),
        (&form.col_sshd, Collection::Sshd),
        (&form.col_nginx, Collection::Nginx),
        (&form.col_base_http, Collection::BaseHttp),
        (&form.col_http_cve, Collection::HttpCve),
        (&form.col_good_actors, Collection::GoodActors),
    ]
    .into_iter()
    .filter(|(value, _)| *value == "on")
    .map(|(_, collection)| collection)
    .collect();
    CrowdsecSettings::new(
        form.ban_hours.trim().parse().ok()?,
        form.watch_ssh == "on",
        form.watch_web == "on",
        picked,
        networks(&form.whitelist)?,
    )
    .ok()
}

pub(super) async fn save(State(state): State<AppState>, request: Protected<SettingsForm>) -> Page {
    let Some(settings) = settings(&request.form) else {
        return invalid();
    };
    let detail = format!(
        "{}h, {} collections, {} whitelisted",
        settings.ban_hours(),
        settings.collections().len(),
        settings.whitelist().len()
    );
    order(
        &state,
        &request.user,
        PAGE,
        "crowdsec.settings",
        &detail,
        DaemonRequest::SetCrowdsecSettings { settings },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct BanForm {
    address: String,
    hours: String,
}

pub(super) async fn ban(State(state): State<AppState>, request: Protected<BanForm>) -> Page {
    let form = &request.form;
    let (Ok(source), Ok(hours)) = (Source::parse(&form.address), form.hours.trim().parse()) else {
        return invalid();
    };
    let Ok(ban) = ManualBan::new(source, hours) else {
        return invalid();
    };
    order(
        &state,
        &request.user,
        PAGE,
        "crowdsec.ban",
        &format!("{source} {hours}h"),
        DaemonRequest::BanAddress { ban },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct PowerForm {
    #[serde(default)]
    enable: String,
}

/// Starts CrowdSec and keeps it on at boot, or stops it and keeps it off.
pub(super) async fn power(State(state): State<AppState>, request: Protected<PowerForm>) -> Page {
    let enabled = request.form.enable == "yes";
    order(
        &state,
        &request.user,
        PAGE,
        "crowdsec.power",
        if enabled { "on" } else { "off" },
        DaemonRequest::CrowdsecPower { enabled },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct WhitelistForm {
    address: String,
}

/// Adds one address or network to the whitelist, as the settings form would.
pub(super) async fn whitelist(
    State(state): State<AppState>,
    request: Protected<WhitelistForm>,
) -> Page {
    let Ok(source) = Source::parse(request.form.address.trim()) else {
        return invalid();
    };
    let Some(DaemonResponse::Crowdsec { status }) =
        ask(&state, DaemonRequest::CrowdsecStatus).await
    else {
        return invalid();
    };
    let now = status.settings;
    let mut list = now.whitelist().to_vec();
    if !list.contains(&source) {
        list.push(source);
    }
    let Ok(settings) = CrowdsecSettings::new(
        now.ban_hours(),
        now.watch_ssh(),
        now.watch_web(),
        now.collections().to_vec(),
        list,
    ) else {
        return invalid();
    };
    order(
        &state,
        &request.user,
        PAGE,
        "crowdsec.whitelist",
        &source.to_string(),
        DaemonRequest::SetCrowdsecSettings { settings },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_are_split_on_lines_and_commas() {
        let list = networks("203.0.113.0/24, 198.51.100.7\n2001:db8::/32").unwrap();
        assert_eq!(list.len(), 3);
        assert!(networks("").unwrap().is_empty());
        assert!(networks("203.0.113.0/24 nonsense").is_none());
        assert!(networks("0.0.0.0/0").is_none());
    }
}
