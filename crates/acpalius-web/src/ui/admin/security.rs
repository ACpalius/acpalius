//! Firewall, CrowdSec bans, and the panel's own locks: two-factor login and
//! API keys.

use acpalius_core::admin::{
    Banned, CrowdsecStatus, Decision, FirewallChange, FirewallStatus, PortRule, ROOT_LOGIN_SETTING,
};
use acpalius_core::auth::{
    new_recovery_codes, new_totp_secret, recovery_digest, token_digest, totp_url, verify_totp,
};
use acpalius_core::db::DbError;
use acpalius_core::db::accounts::{self, ApiKey, User};
use acpalius_core::db::config;
use acpalius_core::firewall_policy::Source;
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::ApiScope;
use acpalius_core::validation::Label;
use askama::Template;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{MethodRouter, get};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Deserialize;

use super::users::{account_enrolment, denied};
use super::{Frame, Outcome, ask, order, page};
use crate::audit;
use crate::auth::api_key::new_token;
use crate::auth::session::{
    CurrentUser, NO_PANEL_PASSWORD, Protected, ROOT_ACCOUNT, reauthenticate, root_login_enabled,
};
use crate::auth::unix_now;
use crate::error::AppError;
use crate::forms;
use crate::i18n::{self, Texts};
use crate::state::AppState;
use crate::ui::{Nothing, Page, redirect, render};

/// A secret on its way into the user's authenticator app.
pub(super) struct Enrolment {
    pub secret: String,
    pub url: String,
    /// Inline SVG made here from the URL, never from user input as markup.
    pub qr: String,
}

impl Enrolment {
    fn new(secret: &str, account: &str) -> Result<Self, AppError> {
        let url = totp_url(secret, account)?;
        let image = QrCode::new(url.as_bytes())?
            .render::<svg::Color>()
            .min_dimensions(200, 200)
            .build();
        // The XML declaration has no place inside an HTML page.
        let qr = image
            .find("<svg")
            .map_or_else(String::new, |start| image[start..].to_owned());
        Ok(Self {
            secret: secret.to_owned(),
            url,
            qr,
        })
    }
}

/// What a search of the CrowdSec bans found.
pub(super) struct Lookup {
    pub query: String,
    pub valid: bool,
    pub bans: Vec<Decision>,
    pub whitelisted: bool,
    /// CrowdSec answered; without it "no bans" would mean nothing.
    pub checked: bool,
}

/// Looks one address up: the bans that cover it, and whether the whitelist does.
async fn lookup(state: &AppState, text: &str, guard: &CrowdsecStatus) -> Lookup {
    let mut found = Lookup {
        query: text.to_owned(),
        valid: false,
        bans: Vec::new(),
        whitelisted: false,
        checked: false,
    };
    let (Ok(address), Ok(source)) = (Banned::parse(text), Source::parse(text)) else {
        return found;
    };
    found.valid = true;
    found.whitelisted = guard
        .settings
        .whitelist()
        .iter()
        .any(|net| net.overlaps(source));
    if let Some(DaemonResponse::Crowdsec { status }) =
        ask(state, DaemonRequest::CrowdsecLookup { address }).await
    {
        found.bans = status.decisions;
        found.checked = true;
    }
    found
}

page!("web/admin/security.html" SecurityTemplate {
    tab: &'static str,
    auto_updates: bool,
    firewall: Option<FirewallStatus>,
    crowdsec: Option<CrowdsecStatus>,
    lookup: Option<Lookup>,
    two_factor: bool,
    root_login: bool,
    malware: Option<super::super::malware::ScanPanel>,
    enrolment: Option<Enrolment>,
    keys: Vec<ApiKey>,
    token: Option<String>
});

pub(super) async fn account(state: &AppState, user: &CurrentUser) -> Result<User, AppError> {
    accounts::find_user(&state.pool, user.username.as_str())
        .await?
        .ok_or_else(|| DbError::NotFound.into())
}

async fn show(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    outcome: &Outcome,
    enrolment: Option<Enrolment>,
    token: Option<String>,
    // The tool whose page is open; empty for the overview.
    tab: &'static str,
) -> Page {
    let two_factor = account(state, &user).await?.totp_secret.is_some();
    // Site managers only have their second factor, on the account page.
    if !user.is_admin() {
        return account_enrolment(state, headers, user, outcome, two_factor, enrolment).await;
    }
    // Only what the open page shows is asked for.
    let shows = |name: &str| tab.is_empty() || tab == name;
    let mut firewall = None;
    if shows("firewall")
        && let Some(DaemonResponse::Firewall { status }) =
            ask(state, DaemonRequest::FirewallStatus).await
    {
        firewall = Some(status);
    }
    let mut crowdsec = None;
    if shows("crowdsec")
        && let Some(DaemonResponse::Crowdsec { status }) =
            ask(state, DaemonRequest::CrowdsecStatus).await
    {
        crowdsec = Some(status);
    }
    let mut lookup_found = None;
    if let Some(guard) = &crowdsec
        && guard.installed
        && !outcome.q.trim().is_empty()
    {
        lookup_found = Some(lookup(state, outcome.q.trim(), guard).await);
    }
    let keys = accounts::list_api_keys(&state.pool).await?;
    let root_login = root_login_enabled(state).await?;
    let malware = if tab == "malware" {
        Some(super::super::malware::for_admin(state).await?)
    } else {
        None
    };
    // World readable; the installer writes it and the owner may change it.
    let auto_updates = std::fs::read_to_string("/etc/apt/apt.conf.d/20auto-upgrades")
        .is_ok_and(|text| text.contains("Unattended-Upgrade \"1\""));
    let frame = Frame::new(state, headers, user, outcome).await;
    render(&SecurityTemplate::of(
        frame,
        "security",
        tab,
        auto_updates,
        firewall,
        crowdsec,
        lookup_found,
        two_factor,
        root_login,
        malware,
        enrolment,
        keys,
        token,
    ))
}

/// The overview (`tab` empty) or one tool's page.
pub(super) fn page(tab: &'static str) -> MethodRouter<AppState> {
    get(
        move |user: CurrentUser,
              State(state): State<AppState>,
              headers: HeaderMap,
              Query(outcome): Query<Outcome>| async move {
            show(&state, &headers, user, &outcome, None, None, tab).await
        },
    )
}

#[derive(Deserialize)]
pub(super) struct FirewallForm {
    change: String,
    #[serde(default)]
    port: String,
    #[serde(default)]
    protocol: String,
}

pub(super) async fn confirm_firewall(
    State(state): State<AppState>,
    request: Protected<NoFields>,
) -> Page {
    order(
        &state,
        &request.user,
        "/admin/security/firewall",
        "firewall.confirm",
        "",
        DaemonRequest::ConfirmFirewall,
    )
    .await
}

#[derive(serde::Deserialize)]
pub(super) struct NoFields {}

pub(super) async fn firewall(
    State(state): State<AppState>,
    request: Protected<FirewallForm>,
) -> Page {
    let form = request.form;
    let rule = PortRule::parse(&form.port, &form.protocol);
    let port = |rule: &PortRule| format!("{}/{}", rule.port, rule.protocol.as_str());
    let (change, detail) = match (form.change.as_str(), rule) {
        ("enable", _) => (FirewallChange::Enable, String::new()),
        ("disable", _) => (FirewallChange::Disable, String::new()),
        ("open", Ok(rule)) => (FirewallChange::Open { rule }, port(&rule)),
        ("close", Ok(rule)) => (FirewallChange::Close { rule }, port(&rule)),
        _ => return redirect("/admin/security/firewall?error=invalid"),
    };
    order(
        &state,
        &request.user,
        "/admin/security/firewall",
        &format!("firewall.{}", form.change),
        &detail,
        DaemonRequest::ManageFirewall { change },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct UnbanForm {
    address: String,
}

pub(super) async fn unban(State(state): State<AppState>, request: Protected<UnbanForm>) -> Page {
    let Ok(address) = Banned::parse(&request.form.address) else {
        return redirect("/admin/security/crowdsec?error=invalid");
    };
    order(
        &state,
        &request.user,
        "/admin/security/crowdsec",
        "crowdsec.unban",
        &address.to_string(),
        DaemonRequest::Unban { address },
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct ApiKeyForm {
    name: String,
    scope: String,
    #[serde(default)]
    allowed_ips: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

pub(super) async fn create_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<ApiKeyForm>,
) -> Page {
    let form = request.form;
    let (Ok(name), Ok(scope), Ok(ips)) = (
        Label::parse(&form.name),
        ApiScope::parse(&form.scope),
        forms::address_list(&form.allowed_ips),
    ) else {
        return redirect("/admin/security/api-keys?error=invalid");
    };
    // A key lasts and needs no sign-in: a borrowed session must not make one.
    let password = form.password;
    if let Err(reason) = reauthenticate(&state, &request.user, password, Some(&form.code)).await? {
        return denied("/admin/security/api-keys", &reason);
    }
    let token = new_token()?;
    match accounts::create_api_key(&state.pool, &name, &token_digest(&token), scope, &ips).await {
        Ok(key) => {
            accounts::set_added_by(&state.pool, accounts::Added::ApiKey, key, request.user.id)
                .await?;
        }
        Err(DbError::Conflict) => return redirect("/admin/security/api-keys?error=exists"),
        Err(error) => return Err(error.into()),
    }
    let actor = request.user.username.as_str().to_owned();
    audit::record(&state, &actor, "api_key.create", &name.to_string(), true).await;
    let outcome = Outcome::default();
    show(
        &state,
        &headers,
        request.user,
        &outcome,
        None,
        Some(token),
        "api-keys",
    )
    .await
}

pub(super) async fn delete_api_key(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<Nothing>,
) -> Page {
    match accounts::delete_api_key(&state.pool, id).await {
        Ok(()) => {
            let actor = request.user.username.as_str();
            audit::record(&state, actor, "api_key.delete", &format!("#{id}"), true).await;
            redirect("/admin/security/api-keys?done=1")
        }
        Err(DbError::NotFound) => redirect("/admin/security/api-keys"),
        Err(error) => Err(error.into()),
    }
}

/// Where the second factor is managed by the person asking.
fn security_path(user: &CurrentUser) -> &'static str {
    if user.is_admin() {
        "/admin/security/two-factor"
    } else {
        "/account"
    }
}

#[derive(Deserialize)]
pub(super) struct PasswordForm {
    password: String,
}

pub(super) async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<PasswordForm>,
) -> Page {
    let user = request.user;
    let found = match reauthenticate(&state, &user, request.form.password, None).await? {
        Ok(found) => found,
        Err(reason) => return denied(security_path(&user), &reason),
    };
    // Replacing a secret that is in use goes through "turn off" first.
    if found.totp_secret.is_some() {
        return redirect(security_path(&user));
    }
    let secret = new_totp_secret()?;
    accounts::set_pending_totp(&state.pool, found.id, &secret).await?;
    state.auth.enrolments.start(user.token_hash());
    let enrolment = Enrolment::new(&secret, found.username.as_str())?;
    let outcome = Outcome::default();
    show(
        &state,
        &headers,
        user,
        &outcome,
        Some(enrolment),
        None,
        "two-factor",
    )
    .await
}

#[derive(Deserialize)]
pub(super) struct CodeForm {
    code: String,
}

pub(super) async fn confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<CodeForm>,
) -> Page {
    let user = request.user;
    let found = account(&state, &user).await?;
    let Some(secret) = found.totp_pending else {
        return redirect(security_path(&user));
    };
    // Only the session that gave the password sees the secret or turns it on.
    if !state.auth.enrolments.is_open(user.token_hash()) {
        return redirect(security_path(&user));
    }
    let now = u64::try_from(unix_now()).unwrap_or(0);
    let Some(step) = verify_totp(&secret, &request.form.code, now) else {
        let enrolment = Enrolment::new(&secret, found.username.as_str())?;
        let outcome = Outcome {
            error: "code".into(),
            done: String::new(),
            q: String::new(),
        };
        return show(
            &state,
            &headers,
            user,
            &outcome,
            Some(enrolment),
            None,
            "two-factor",
        )
        .await;
    };
    accounts::enable_totp(&state.pool, found.id, step, user.token_hash()).await?;
    audit::record(&state, user.username.as_str(), "2fa.on", "", true).await;
    // Shown this once: only their digests are stored.
    let codes = new_recovery_codes()?;
    let hashes: Vec<String> = codes.iter().filter_map(|c| recovery_digest(c)).collect();
    accounts::replace_recovery_codes(&state.pool, found.id, &hashes).await?;
    render(&RecoveryCodes {
        t: i18n::from_request(&headers),
        csrf: None,
        account: String::new(),
        admin: false,
        codes,
        back: security_path(&user),
    })
}

#[derive(Template)]
#[template(path = "web/recovery_codes.html")]
struct RecoveryCodes {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    codes: Vec<String>,
    back: &'static str,
}

#[derive(Deserialize)]
pub(super) struct RootLoginForm {
    /// `yes` allows the root sign-in, anything else ends it.
    enable: String,
    password: String,
    #[serde(default)]
    code: String,
}

/// Lets the server's own `root` login sign in to the panel, or stops it. Not
/// advised, so it asks for the password again and is written to the log.
pub(super) async fn root_login(
    State(state): State<AppState>,
    request: Protected<RootLoginForm>,
) -> Page {
    let user = request.user;
    let form = request.form;
    let enable = form.enable == "yes";
    let path = "/admin/security/root-login";
    if let Err(reason) = reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        return denied(path, &reason);
    }
    config::set_setting(
        &state.pool,
        ROOT_LOGIN_SETTING,
        if enable { "on" } else { "off" },
    )
    .await?;
    if !enable {
        // Whoever came in that way is signed out with it.
        let root = accounts::find_user(&state.pool, ROOT_ACCOUNT).await?;
        if let Some(root) = root.filter(|root| root.password_hash == NO_PANEL_PASSWORD) {
            accounts::delete_sessions_of(&state.pool, root.id).await?;
        }
    }
    let action = if enable {
        "root_login.on"
    } else {
        "root_login.off"
    };
    audit::record(&state, user.username.as_str(), action, "", true).await;
    tracing::warn!(user = %user.username, enabled = enable, "root sign-in to the panel changed");
    redirect("/admin/security/root-login?done=1")
}

#[derive(Deserialize)]
pub(super) struct DisableForm {
    password: String,
    code: String,
}

pub(super) async fn disable(
    State(state): State<AppState>,
    request: Protected<DisableForm>,
) -> Page {
    let user = request.user;
    let form = request.form;
    let found = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(found) => found,
        Err(reason) => return denied(security_path(&user), &reason),
    };
    accounts::disable_totp(&state.pool, found.id).await?;
    audit::record(&state, user.username.as_str(), "2fa.off", "", true).await;
    redirect(security_path(&user))
}
