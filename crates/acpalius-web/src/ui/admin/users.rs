//! Panel accounts, and the page where anyone changes their own login. Accounts
//! live in `state.db` alone; the daemon has nothing to do for them.

use std::collections::HashMap;

use acpalius_core::admin::{EmailAddress, Secret};
use acpalius_core::db::accounts::{self, Account};
use acpalius_core::db::cloudflare::{self, CloudflareAccount};
use acpalius_core::db::{self as db, DbError, panel};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{Role, SiteCountLimit};
use acpalius_core::validation::{SiteId, Username};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use super::security::{Enrolment, account};
use super::{Frame, Outcome, page};
use crate::audit;
use crate::auth::session::{CurrentUser, Denied, Protected, hash_new_password, reauthenticate};
use crate::error::AppError;
use crate::ipc_client;
use crate::state::AppState;
use crate::ui::{Page, not_found, parse_site_id, redirect, render};
use std::time::Duration;

page!("web/admin/users.html" UsersTemplate {
    users: Vec<Account>,
    site_names: HashMap<SiteId, String>
});
page!("web/account.html" AccountTemplate {
    two_factor: bool,
    enrolment: Option<Enrolment>,
    cloudflare: Option<CloudflareAccount>,
    email: Option<String>
});

/// Back to `page` with why the login of the person was not accepted.
pub(super) fn denied(page: &str, reason: &Denied) -> Page {
    let code = match reason {
        Denied::Password => "password",
        Denied::Code => "code",
        Denied::Limited => "limited",
    };
    redirect(&format!("{page}?error={code}"))
}

pub(super) async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let users = accounts::list_users(&state.pool).await?;
    // Only the names of sites somebody manages: the page never lists every site.
    let mut site_names = HashMap::new();
    for id in users.iter().flat_map(|user| user.sites.iter().copied()) {
        if let std::collections::hash_map::Entry::Vacant(entry) = site_names.entry(id) {
            match db::get_site(&state.pool, id).await {
                Ok(site) => {
                    entry.insert(site.domain.as_str().to_owned());
                }
                Err(DbError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&UsersTemplate::of(frame, "users", users, site_names))
}

#[derive(Deserialize)]
pub(super) struct SiteSearch {
    #[serde(default)]
    q: String,
}

/// Sites whose domain has `q` in it, for the pickers; at most a few.
pub(super) async fn site_search(
    _user: CurrentUser,
    State(state): State<AppState>,
    Query(search): Query<SiteSearch>,
) -> Result<axum::Json<Vec<serde_json::Value>>, AppError> {
    let found = panel::search_sites(&state.pool, &search.q).await?;
    Ok(axum::Json(
        found
            .into_iter()
            .map(|(id, domain)| serde_json::json!({ "id": id.get(), "domain": domain.as_str() }))
            .collect(),
    ))
}

/// The ticked `site_<id>` boxes that name a site there is.
async fn chosen_sites(
    state: &AppState,
    fields: &HashMap<String, String>,
) -> Result<Vec<SiteId>, AppError> {
    let ticked: Vec<SiteId> = fields
        .keys()
        .filter_map(|key| parse_site_id(key.strip_prefix("site_")?))
        .collect();
    let mut sites: Vec<SiteId> = panel::list_sites(&state.pool)
        .await?
        .into_iter()
        .map(|site| site.id)
        .filter(|id| ticked.contains(id))
        .collect();
    sites.sort_by_key(|id| id.get());
    Ok(sites)
}

#[derive(Deserialize)]
pub(super) struct NewUserForm {
    username: String,
    /// Where Let's Encrypt writes to, among other things.
    email: String,
    new_password: String,
    max_sites: String,
    /// The administrator's own.
    password: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    role: String,
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

pub(super) async fn create(State(state): State<AppState>, request: Protected<NewUserForm>) -> Page {
    let (user, form) = (request.user, request.form);
    // Without a choice the account gets the lesser role.
    let role = if form.role.is_empty() {
        Ok(Role::SiteManager)
    } else {
        Role::parse(&form.role)
    };
    let (Ok(username), Ok(role)) = (Username::parse(form.username.trim()), role) else {
        return redirect("/admin/users?error=invalid");
    };
    let Ok(email) = EmailAddress::parse(form.email.trim()) else {
        return redirect("/admin/users?error=invalid");
    };
    let Some(max_sites) = form
        .max_sites
        .trim()
        .parse::<u32>()
        .ok()
        .and_then(|value| SiteCountLimit::new(value).ok())
    else {
        return redirect("/admin/users?error=invalid");
    };
    if let Err(reason) = reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        return denied("/admin/users", &reason);
    }
    let Some(hash) = hash_new_password(&state, form.new_password).await? else {
        return redirect("/admin/users?error=password_length");
    };
    let sites = chosen_sites(&state, &form.rest).await?;
    match accounts::create_account(&state.pool, &username, &hash, role, &sites, max_sites).await {
        Ok(id) => {
            accounts::set_email(&state.pool, id, &email).await?;
            let detail = format!("{username} ({})", role.as_str());
            audit::record(&state, user.username.as_str(), "user.create", &detail, true).await;
            redirect("/admin/users?done=1")
        }
        Err(DbError::Conflict) => redirect("/admin/users?error=exists"),
        Err(DbError::LimitExceeded) => redirect("/admin/users?error=site_limit"),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct AccessForm {
    password: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    role: String,
    /// Empty keeps the account's password.
    #[serde(default)]
    new_password: String,
    max_sites: String,
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

pub(super) async fn change_access(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<AccessForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let Ok(role) = Role::parse(&form.role) else {
        return redirect("/admin/users?error=invalid");
    };
    let Some(max_sites) = form
        .max_sites
        .trim()
        .parse::<u32>()
        .ok()
        .and_then(|value| SiteCountLimit::new(value).ok())
    else {
        return redirect("/admin/users?error=invalid");
    };
    let own = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(own) => own,
        Err(reason) => return denied("/admin/users", &reason),
    };
    if own.id == id {
        return redirect("/admin/users?error=self");
    }
    let hash = if form.new_password.is_empty() {
        None
    } else {
        match hash_new_password(&state, form.new_password).await? {
            Some(hash) => Some(hash),
            None => return redirect("/admin/users?error=password_length"),
        }
    };
    let sites = chosen_sites(&state, &form.rest).await?;
    let was_admin = accounts::role_of(&state.pool, id).await? == Some(Role::Admin);
    match accounts::set_access(&state.pool, id, role, &sites, max_sites).await {
        Ok(()) => {}
        Err(DbError::NotFound) => return not_found(),
        Err(DbError::Conflict) => return redirect("/admin/users?error=last_admin"),
        Err(DbError::LimitExceeded) => return redirect("/admin/users?error=site_limit"),
        Err(error) => return Err(error.into()),
    }
    if let Some(hash) = &hash {
        // No session is kept: whoever held the account has to log in again.
        accounts::set_password(&state.pool, id, hash, "").await?;
    }
    if was_admin && (role != Role::Admin || hash.is_some()) {
        revoke_admin(&state).await;
    }
    let reset = if hash.is_some() { ", new password" } else { "" };
    let detail = format!("#{id} ({}){reset}", role.as_str());
    audit::record(&state, user.username.as_str(), "user.change", &detail, true).await;
    redirect("/admin/users?done=1")
}

#[derive(Deserialize)]
pub(super) struct ProofForm {
    password: String,
    #[serde(default)]
    code: String,
}

/// Tells the daemon that somebody stopped being an administrator.
async fn revoke_admin(state: &AppState) {
    let wait = Duration::from_secs(30);
    let done = ipc_client::request(&state.daemon_socket, DaemonRequest::RevokeAdmin, wait).await;
    if !matches!(done, Some(DaemonResponse::Done)) {
        tracing::warn!("the daemon did not take back the administrator's database login");
    }
}

pub(super) async fn delete(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<ProofForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let own = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(own) => own,
        Err(reason) => return denied("/admin/users", &reason),
    };
    if own.id == id {
        return redirect("/admin/users?error=self");
    }
    let was_admin = accounts::role_of(&state.pool, id).await? == Some(Role::Admin);
    match accounts::delete_user(&state.pool, id).await {
        Ok(()) => {
            if was_admin {
                revoke_admin(&state).await;
            }
            let detail = format!("#{id}");
            audit::record(&state, user.username.as_str(), "user.delete", &detail, true).await;
            redirect("/admin/users?done=1")
        }
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Conflict) => redirect("/admin/users?error=self"),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
pub(super) struct PasswordChangeForm {
    password: String,
    #[serde(default)]
    code: String,
    new_password: String,
    repeat: String,
}

pub(super) async fn change_password(
    State(state): State<AppState>,
    request: Protected<PasswordChangeForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let back = if user.is_admin() {
        "/admin/users"
    } else {
        "/account"
    };
    if form.new_password != form.repeat {
        return redirect(&format!("{back}?error=repeat"));
    }
    let own = match reauthenticate(&state, &user, form.password, Some(&form.code)).await? {
        Ok(own) => own,
        Err(reason) => return denied(back, &reason),
    };
    let Some(hash) = hash_new_password(&state, form.new_password).await? else {
        return redirect(&format!("{back}?error=password_length"));
    };
    accounts::set_password(&state.pool, own.id, &hash, user.token_hash()).await?;
    audit::record(&state, user.username.as_str(), "password.change", "", true).await;
    redirect(&format!("{back}?done=1"))
}

pub(super) async fn account_page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(outcome): Query<Outcome>,
) -> Page {
    let two_factor = account(&state, &user).await?.totp_secret.is_some();
    let linked = cloudflare::account(&state.pool, user.id).await?;
    let email = accounts::email(&state.pool, user.id).await?;
    let frame = Frame::new(&state, &headers, user, &outcome).await;
    render(&AccountTemplate::of(
        frame, "account", two_factor, None, linked, email,
    ))
}

#[derive(Deserialize)]
pub(super) struct EmailForm {
    #[serde(default)]
    email: String,
}

/// The person's own contact address. Nobody else's can be changed here.
pub(super) async fn own_email(
    State(state): State<AppState>,
    request: Protected<EmailForm>,
) -> Page {
    let Ok(email) = EmailAddress::parse(request.form.email.trim()) else {
        return redirect("/account?error=invalid");
    };
    accounts::set_email(&state.pool, request.user.id, &email).await?;
    audit::record(
        &state,
        request.user.username.as_str(),
        "email.change",
        "",
        true,
    )
    .await;
    redirect("/account?done=1")
}

#[derive(Deserialize)]
pub(super) struct CloudflareForm {
    #[serde(default)]
    token: String,
    #[serde(default)]
    remove: String,
}

/// Connects or disconnects the Cloudflare token of the person asking. A token
/// is only ever stored for the account that sent it; nobody can lend theirs.
pub(super) async fn cloudflare(
    State(state): State<AppState>,
    request: Protected<CloudflareForm>,
) -> Page {
    let (token, action) = if request.form.remove.is_empty() {
        let Ok(token) = Secret::parse(request.form.token.trim()) else {
            return redirect("/account?error=invalid");
        };
        (Some(token), "cloudflare.save")
    } else {
        (None, "cloudflare.remove")
    };
    let change = DaemonRequest::SetCloudflareToken {
        user_id: request.user.id,
        token,
    };
    super::order(&state, &request.user, "/account", action, "", change).await
}

/// The account page with a second factor being set up, for site managers.
pub(super) async fn account_enrolment(
    state: &AppState,
    headers: &HeaderMap,
    user: CurrentUser,
    outcome: &Outcome,
    two_factor: bool,
    enrolment: Option<Enrolment>,
) -> Page {
    let linked = cloudflare::account(&state.pool, user.id).await?;
    let email = accounts::email(&state.pool, user.id).await?;
    let frame = Frame::new(state, headers, user, outcome).await;
    render(&AccountTemplate::of(
        frame, "account", two_factor, enrolment, linked, email,
    ))
}
