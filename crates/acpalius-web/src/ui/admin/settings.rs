//! The server's identity, how the panel is reached and what it may tell other
//! services.

use std::fs;

use acpalius_core::acme::{ACME_STAGING_SETTING, AcmeMethod, AcmeProblem};
use acpalius_core::admin::{
    Certificate, Channel, Credential, EmailAddress, HookUrl, Hostname, NotifyTarget,
    PANEL_DOMAIN_SETTING, PANEL_PORT_SETTING, PanelAccess, Secret, Timezone,
};
use acpalius_core::certificate::format_date;
use acpalius_core::db::{acme as acme_store, cloudflare, config};
use acpalius_core::dns::DnsProblem;
use acpalius_core::ftp::FtpLimits;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::pointing::Pointing;
use acpalius_core::resolver::{RESOLVER_SETTING, Resolver};
use acpalius_core::validation::DomainName;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::{Frame, Outcome, order, order_within, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, redirect, render};

const BACK: &str = "/admin/settings";
/// Let's Encrypt may take a few minutes; the daemon gives up before this.
const LE_WAIT: std::time::Duration = std::time::Duration::from_secs(240);

/// The panel's Let's Encrypt certificate, as the Panel Access card shows it.
struct PanelLe {
    /// Whether the panel's certificate is one the server renews.
    active: bool,
    /// `http` or `dns`.
    method: &'static str,
    expires: String,
    /// The code of why the last renewal failed; empty if it did not.
    failure: String,
    /// Whether the person looking has their own Cloudflare token.
    cloudflare: bool,
}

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
    channels: Vec<ChannelState>,
    acme_staging: bool,
    panel_le: PanelLe,
    ftp_on: bool,
    ftp_tls_required: bool,
    ftp_limits: acpalius_core::ftp::FtpLimits,
    dns_choice: &'static str,
    dns_custom: String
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
    let server_ip = server_ip.split_whitespace().collect::<Vec<_>>().join("\n");
    let detected_ip = state
        .detected_ips
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let panel_domain = read(PANEL_DOMAIN_SETTING).await?.unwrap_or_default();
    let panel_port = read(PANEL_PORT_SETTING)
        .await?
        .unwrap_or_else(|| "8870".to_owned());
    let mut channels = Vec::new();
    for channel in Channel::ALL {
        channels.push(ChannelState {
            channel,
            saved: read(channel.setting()).await?.is_some(),
        });
    }
    let acme_staging = read(ACME_STAGING_SETTING).await?.is_some_and(|v| v == "1");
    let ftp_on = read(acpalius_core::ftp::FTP_SETTING).await?.as_deref() == Some("on");
    let ftp_tls_required =
        read(acpalius_core::ftp::FTP_TLS_SETTING).await?.as_deref() != Some("off");
    let ftp_limits = read(acpalius_core::ftp::FTP_LIMITS_SETTING)
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let renewal = acme_store::panel_renewal(&state.pool).await?;
    let panel_le = PanelLe {
        active: renewal.as_ref().is_some_and(|r| r.domain == panel_domain),
        method: renewal.as_ref().map_or("http", |r| r.method.as_str()),
        expires: renewal
            .as_ref()
            .map(|r| format_date(r.not_after))
            .unwrap_or_default(),
        failure: renewal
            .as_ref()
            .map(|r| r.last_error.clone())
            .unwrap_or_default(),
        cloudflare: cloudflare::account(&state.pool, user.id).await?.is_some(),
    };
    let resolver = Resolver::from_stored(&read(RESOLVER_SETTING).await?.unwrap_or_default());
    let dns_custom = match &resolver {
        Resolver::Custom(list) => list
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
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
        channels,
        acme_staging,
        panel_le,
        ftp_on,
        ftp_tls_required,
        ftp_limits,
        resolver.name(),
        dns_custom,
    ))
}

#[derive(Deserialize)]
pub(super) struct DnsForm {
    resolver: String,
    #[serde(default)]
    custom: String,
}

pub(super) async fn dns(State(state): State<AppState>, request: Protected<DnsForm>) -> Page {
    let Ok(resolver) = Resolver::parse(&request.form.resolver, &request.form.custom) else {
        return redirect("/admin/settings?error=invalid#dns");
    };
    let detail = resolver.stored();
    let change = DaemonRequest::SetResolver { resolver };
    // Restarting the resolver and asking it takes a moment.
    let wait = std::time::Duration::from_secs(40);
    order_within(
        &state,
        &request.user,
        "/admin/settings",
        "server.dns",
        &detail,
        change,
        wait,
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct AcmeForm {
    #[serde(default)]
    staging: String,
}

/// Let's Encrypt's test servers or the real ones, for every site.
pub(super) async fn acme(State(state): State<AppState>, request: Protected<AcmeForm>) -> Page {
    let enabled = request.form.staging == "yes";
    let detail = if enabled { "staging" } else { "production" };
    let change = DaemonRequest::SetAcmeStaging { enabled };
    order(
        &state,
        &request.user,
        BACK,
        "ssl.acme_server",
        detail,
        change,
    )
    .await
}

/// The code the page shows for a refused certificate request. Only codes the
/// daemon is known to use pass; nothing else of its message reaches a page.
fn certificate_failure(code: ErrorCode, message: &str) -> &'static str {
    match code {
        ErrorCode::Rejected => AcmeProblem::from_code(message)
            .map(AcmeProblem::code)
            .or_else(|| DnsProblem::from_code(message).map(DnsProblem::code))
            .unwrap_or("refused"),
        ErrorCode::ConfigRejected => "ssl_config",
        ErrorCode::Refused => "refused",
        _ => "daemon",
    }
}

#[derive(Deserialize)]
pub(super) struct PanelLeForm {
    #[serde(default)]
    method: String,
}

/// A Let's Encrypt certificate for the panel's own name. The administrator's
/// own Cloudflare token is the only one a DNS challenge may use.
pub(super) async fn panel_letsencrypt(
    State(state): State<AppState>,
    request: Protected<PanelLeForm>,
) -> Page {
    let Some(method) = AcmeMethod::parse(&request.form.method) else {
        return redirect("/admin/settings?error=invalid");
    };
    let ask = DaemonRequest::IssuePanelLetsEncrypt {
        user_id: request.user.id,
        method,
    };
    let failure = match ipc_client::request(&state.daemon_socket, ask, LE_WAIT).await {
        Some(DaemonResponse::Done) => None,
        Some(DaemonResponse::Error { code, message }) => Some(certificate_failure(code, &message)),
        _ => Some("daemon"),
    };
    audit::record(
        &state,
        request.user.username.as_str(),
        "panel.letsencrypt",
        method.as_str(),
        failure.is_none(),
    )
    .await;
    match failure {
        None => redirect("/admin/settings?done=1#panel"),
        Some(code) => redirect(&format!("/admin/settings?error={code}#panel")),
    }
}

#[derive(Deserialize)]
pub(super) struct AddressForm {
    #[serde(default)]
    server_ip: String,
}

/// The addresses shown to people, IPv4 and IPv6, one per line; nothing on the
/// server depends on them.
pub(super) async fn save_address(
    State(state): State<AppState>,
    request: Protected<AddressForm>,
) -> Page {
    // Stored in the parsed form; empty goes back to the detected addresses.
    let Some(list) = crate::ui::parse_addresses(&request.form.server_ip) else {
        return redirect("/admin/settings?error=invalid");
    };
    let value = list
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    config::set_setting(&state.pool, "server_ip", &value).await?;
    let actor = request.user.username.as_str();
    audit::record(
        &state,
        actor,
        "settings.address",
        &value.replace('\n', ", "),
        true,
    )
    .await;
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
            Channel::Ntfy => NotifyTarget::Ntfy { url: url()? },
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

#[derive(Deserialize)]
pub(super) struct SecureForm {
    #[serde(alias = "hostname")]
    domain: String,
    #[serde(default)]
    method: String,
    /// `yes`: the name leads here through a proxy, so DNS shows other addresses.
    #[serde(default)]
    through_proxy: String,
}

/// One step for the panel: gives it this name and gets a Let's Encrypt
/// certificate for it. With the HTTP proof the name has to point here already,
/// unless the person says it is reached through a proxy, so a name that does
/// not is refused before anything changes. The daemon puts the old access back
/// if no certificate can be had; on success the browser goes to the new name.
pub(super) async fn secure_panel(
    State(state): State<AppState>,
    request: Protected<SecureForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let text = form.domain.trim().to_ascii_lowercase();
    let Ok(domain) = DomainName::parse(&text) else {
        return redirect("/admin/settings?error=invalid#panel");
    };
    let method = if form.method.is_empty() {
        AcmeMethod::Http
    } else if let Some(method) = AcmeMethod::parse(&form.method) {
        method
    } else {
        return redirect("/admin/settings?error=invalid#panel");
    };
    if method == AcmeMethod::Http
        && form.through_proxy != "yes"
        && crate::ui::pointing::look(&state, domain.as_str())
            .await?
            .pointing
            != Pointing::Here
    {
        return redirect("/admin/settings?error=dns_not_here#panel");
    }
    let name = domain.to_string();
    let ask = DaemonRequest::SecurePanel {
        user_id: user.id,
        domain,
        method,
    };
    let failure = match ipc_client::request(&state.daemon_socket, ask, LE_WAIT).await {
        Some(DaemonResponse::Done) => None,
        Some(DaemonResponse::Error { code, message }) => Some(certificate_failure(code, &message)),
        _ => Some("daemon"),
    };
    audit::record(
        &state,
        user.username.as_str(),
        "panel.letsencrypt",
        &format!("{name}, {}", method.as_str()),
        failure.is_none(),
    )
    .await;
    match failure {
        None => {
            // The panel's name is the server's name too.
            if let Ok(hostname) = Hostname::parse(&name) {
                let change = DaemonRequest::SetHostname { hostname };
                let done = ipc_client::request(&state.daemon_socket, change, LE_WAIT).await;
                let ok = matches!(done, Some(DaemonResponse::Done));
                audit::record(&state, user.username.as_str(), "server.hostname", &name, ok).await;
            }
            redirect(&format!("https://{name}/admin/settings?done=1#panel"))
        }
        // The earlier address still works.
        Some(code) => redirect(&format!("/admin/settings?error={code}#panel")),
    }
}

#[derive(Deserialize)]
pub(super) struct FtpForm {
    #[serde(default)]
    enabled: String,
    #[serde(default)]
    tls: String,
    #[serde(default)]
    max_clients: String,
    #[serde(default)]
    per_ip: String,
    #[serde(default)]
    idle_minutes: String,
    // "instance": the form of Service Settings, which it goes back to.
    #[serde(default)]
    back: String,
}

/// Starts or stops the FTP server for every site. Plain FTP carries
/// passwords unencrypted, so TLS stays required unless it is switched off on
/// purpose.
pub(super) async fn ftp(State(state): State<AppState>, request: Protected<FtpForm>) -> Page {
    let enabled = request.form.enabled == "yes";
    let require_tls = request.form.tls == "yes";
    let page = if request.form.back == "instance" {
        "/admin/instance/settings/ftp"
    } else {
        "/admin/settings#ftp"
    };
    let number = |text: &str| text.trim().parse().ok();
    let form = &request.form;
    let Some(limits) = number(&form.max_clients)
        .zip(number(&form.per_ip))
        .zip(number(&form.idle_minutes))
        .and_then(|((clients, per_ip), idle)| FtpLimits::new(clients, per_ip, idle).ok())
    else {
        return redirect(&format!(
            "{}?error=invalid",
            page.split('#').next().unwrap_or(page)
        ));
    };
    let detail = match (enabled, require_tls) {
        (false, _) => "off",
        (true, true) => "on, tls required",
        (true, false) => "on, plain allowed",
    };
    let change = DaemonRequest::SetFtp {
        enabled,
        require_tls,
        limits,
    };
    order(&state, &request.user, page, "ftp.server", detail, change).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_shows_a_known_code_and_nothing_of_the_daemons_words() {
        assert_eq!(
            certificate_failure(ErrorCode::Rejected, "acme_challenge"),
            "acme_challenge"
        );
        assert_eq!(
            certificate_failure(ErrorCode::Rejected, "dns_no_token"),
            "dns_no_token"
        );
        assert_eq!(
            certificate_failure(ErrorCode::Rejected, "acme_not_admin"),
            "acme_not_admin"
        );
        assert_eq!(
            certificate_failure(ErrorCode::Rejected, "token cf-SECRET-123 refused"),
            "refused"
        );
        assert_eq!(
            certificate_failure(ErrorCode::ConfigRejected, "anything"),
            "ssl_config"
        );
        assert_eq!(certificate_failure(ErrorCode::Internal, "x"), "daemon");
    }
}
