//! The server's identity, how the panel is reached and what it may tell other
//! services.

use std::fs;
use std::net::IpAddr;

use acpalius_core::admin::{
    CLOUDFLARE_SETTING, Certificate, Channel, Credential, EmailAddress, HookUrl, Hostname,
    NotifyTarget, PANEL_DOMAIN_SETTING, PANEL_PORT_SETTING, PanelAccess, Secret, Timezone,
};
use acpalius_core::db::config;
use acpalius_core::ipc::DaemonRequest;
use acpalius_core::validation::DomainName;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

const BACK: &str = "/admin/settings";

struct ChannelState {
    channel: Channel,
    saved: bool,
}

page!("web/admin/settings.html" SettingsTemplate {
    server_ip: String,
    detected_ip: String,
    zones: Vec<String>,
    panel_domain: String,
    panel_port: String,
    cloudflare: bool,
    channels: Vec<ChannelState>
});

/// The zones the server knows, from the table that ships with them.
fn zones(current: Option<&str>) -> Vec<String> {
    let table = fs::read_to_string("/usr/share/zoneinfo/zone1970.tab").unwrap_or_default();
    let mut zones: Vec<String> = table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| Some(line.split('\t').nth(2)?.to_owned()))
        .collect();
    zones.push("UTC".into());
    if let Some(current) = current {
        zones.push(current.to_owned());
    }
    zones.sort();
    zones.dedup();
    zones
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let read = async |name: &str| config::setting(&state.pool, name).await;
    let server_ip = read("server_ip").await?.unwrap_or_default();
    let detected_ip = state
        .detected_ip
        .map(|ip| ip.to_string())
        .unwrap_or_default();
    let panel_domain = read(PANEL_DOMAIN_SETTING).await?.unwrap_or_default();
    let panel_port = read(PANEL_PORT_SETTING)
        .await?
        .unwrap_or_else(|| "8870".to_owned());
    let cloudflare = read(CLOUDFLARE_SETTING).await?.is_some();
    let mut channels = Vec::new();
    for channel in Channel::ALL {
        channels.push(ChannelState {
            channel,
            saved: read(channel.setting()).await?.is_some(),
        });
    }
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    let zones = zones(
        frame
            .server
            .as_ref()
            .map(|band| band.info.timezone.as_str()),
    );
    render(&SettingsTemplate::of(
        frame,
        "settings",
        server_ip,
        detected_ip,
        zones,
        panel_domain,
        panel_port,
        cloudflare,
        channels,
    ))
}

#[derive(Deserialize)]
pub(super) struct AddressForm {
    #[serde(default)]
    server_ip: String,
}

/// The address shown to people; nothing on the server depends on it.
pub(super) async fn save_address(
    State(state): State<AppState>,
    request: Protected<AddressForm>,
) -> Page {
    let text = request.form.server_ip.trim();
    // Stored in the parsed form; empty goes back to the detected address.
    let value = match text.parse::<IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) if text.is_empty() => String::new(),
        Err(_) => return redirect("/admin/settings?error=invalid"),
    };
    config::set_setting(&state.pool, "server_ip", &value).await?;
    let actor = request.user.username.as_str();
    audit::record(&state, actor, "settings.address", &value, true).await;
    redirect("/admin/settings?done=1")
}

#[derive(Deserialize)]
pub(super) struct HostnameForm {
    hostname: String,
}

pub(super) async fn hostname(
    State(state): State<AppState>,
    request: Protected<HostnameForm>,
) -> Page {
    let Ok(hostname) = Hostname::parse(&request.form.hostname.trim().to_ascii_lowercase()) else {
        return redirect("/admin/settings?error=invalid");
    };
    let detail = hostname.to_string();
    let change = DaemonRequest::SetHostname { hostname };
    order(
        &state,
        &request.user,
        BACK,
        "server.hostname",
        &detail,
        change,
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct TimezoneForm {
    timezone: String,
}

pub(super) async fn timezone(
    State(state): State<AppState>,
    request: Protected<TimezoneForm>,
) -> Page {
    let Ok(timezone) = Timezone::parse(&request.form.timezone) else {
        return redirect("/admin/settings?error=invalid");
    };
    let detail = timezone.to_string();
    let change = DaemonRequest::SetTimezone { timezone };
    order(
        &state,
        &request.user,
        BACK,
        "server.timezone",
        &detail,
        change,
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct PanelForm {
    port: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    certificate: String,
    #[serde(default)]
    chain: String,
    #[serde(default)]
    key: String,
}

impl PanelForm {
    fn access(self) -> Option<PanelAccess> {
        let port: u16 = self.port.trim().parse().ok().filter(|port| *port >= 1024)?;
        let domain = self.domain.trim().to_ascii_lowercase();
        let domain = if domain.is_empty() {
            None
        } else {
            Some(DomainName::parse(&domain).ok()?)
        };
        // Browsers send CRLF; PEM files carry plain newlines.
        let pem = |text: String| text.replace("\r\n", "\n");
        let certificate = match self.certificate.as_str() {
            "keep" | "" => Certificate::Keep,
            "self_signed" => Certificate::SelfSigned,
            "provided" => Certificate::Provided {
                chain: pem(self.chain),
                key: pem(self.key),
            },
            _ => return None,
        };
        Some(PanelAccess {
            port,
            domain,
            certificate,
        })
    }
}

pub(super) async fn panel(State(state): State<AppState>, request: Protected<PanelForm>) -> Page {
    let Some(access) = request.form.access() else {
        return redirect("/admin/settings?error=invalid");
    };
    let domain = access.domain.as_ref().map_or("-", |domain| domain.as_str());
    let detail = format!("port {}, {domain}", access.port);
    let change = DaemonRequest::SetPanelAccess { access };
    order(&state, &request.user, BACK, "panel.access", &detail, change).await
}

#[derive(Deserialize)]
pub(super) struct CloudflareForm {
    #[serde(default)]
    token: String,
    #[serde(default)]
    remove: String,
}

pub(super) async fn cloudflare(
    State(state): State<AppState>,
    request: Protected<CloudflareForm>,
) -> Page {
    let (token, action) = if request.form.remove.is_empty() {
        let Ok(token) = Secret::parse(request.form.token.trim()) else {
            return redirect("/admin/settings?error=invalid");
        };
        (Some(token), "cloudflare.save")
    } else {
        (None, "cloudflare.remove")
    };
    let change = DaemonRequest::SetCloudflareToken { token };
    order(&state, &request.user, BACK, action, "", change).await
}

#[derive(Deserialize)]
pub(super) struct NotifyForm {
    channel: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    chat: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

impl NotifyForm {
    fn target(&self) -> Option<NotifyTarget> {
        let url = || HookUrl::parse(self.url.trim()).ok();
        Some(match Channel::parse(&self.channel).ok()? {
            Channel::Telegram => NotifyTarget::Telegram {
                token: Secret::parse(self.token.trim()).ok()?,
                chat: Secret::parse(self.chat.trim()).ok()?,
            },
            Channel::Discord => NotifyTarget::Discord { url: url()? },
            Channel::Webhook => NotifyTarget::Webhook { url: url()? },
            Channel::Email => NotifyTarget::Email {
                host: DomainName::parse(self.host.trim()).ok()?,
                port: self.port.trim().parse().ok().filter(|port| *port > 0)?,
                username: Credential::parse(self.username.trim()).ok()?,
                // Spaces can be part of a password.
                password: Credential::parse(&self.password).ok()?,
                from: EmailAddress::parse(self.from.trim()).ok()?,
                to: EmailAddress::parse(self.to.trim()).ok()?,
            },
        })
    }
}

pub(super) async fn notify(State(state): State<AppState>, request: Protected<NotifyForm>) -> Page {
    let Some(target) = request.form.target() else {
        return redirect("/admin/settings?error=invalid");
    };
    let detail = target.channel().as_str();
    let change = DaemonRequest::SetNotification { target };
    order(&state, &request.user, BACK, "notify.save", detail, change).await
}

#[derive(Deserialize)]
pub(super) struct ChannelForm {
    channel: String,
}

pub(super) async fn test(State(state): State<AppState>, request: Protected<ChannelForm>) -> Page {
    let Ok(channel) = Channel::parse(&request.form.channel) else {
        return redirect("/admin/settings?error=invalid");
    };
    let change = DaemonRequest::TestNotification { channel };
    let detail = channel.as_str();
    order(&state, &request.user, BACK, "notify.test", detail, change).await
}

pub(super) async fn remove(State(state): State<AppState>, request: Protected<ChannelForm>) -> Page {
    let Ok(channel) = Channel::parse(&request.form.channel) else {
        return redirect("/admin/settings?error=invalid");
    };
    let change = DaemonRequest::RemoveNotification { channel };
    let detail = channel.as_str();
    order(&state, &request.user, BACK, "notify.remove", detail, change).await
}
