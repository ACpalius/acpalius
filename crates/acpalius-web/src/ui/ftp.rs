//! The FTP accounts of a site, on the SSH/FTP tab. An account is a user name,
//! a password and one folder of the site it is shut into. Only the password's
//! hash is stored; a generated password is shown once.

use acpalius_core::auth::{crypt_password, random_token};
use acpalius_core::db::{DbError, ftp as store};
use acpalius_core::dbauth::CHOSEN_LENGTH;
use acpalius_core::ftp::{FTP_PORT, FTP_SETTING, FTP_TLS_SETTING, FtpFolder, FtpHash, FtpName};
use acpalius_core::models::Site;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::post;
use serde::Deserialize;

use super::site::SiteTemplate;
use super::{AppError, Nothing, Page, find_site, not_found, redirect, render};
use crate::audit;
use crate::auth::session::{CurrentUser, Protected};
use crate::state::AppState;
use acpalius_core::db::accounts;

/// A generated password's length.
const GENERATED_LENGTH: usize = 20;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/sites/{id}/ftp", post(create))
        .route("/sites/{id}/ftp/{account}/password", post(password))
        .route("/sites/{id}/ftp/{account}/toggle", post(toggle))
        .route("/sites/{id}/ftp/{account}/delete", post(delete))
}

pub(super) struct Row {
    pub id: i64,
    pub name: String,
    /// The folder as the account sees the site, under the project folder.
    pub folder: String,
    pub enabled: bool,
}

/// A password that is shown this once.
pub(super) struct Fresh {
    pub name: String,
    pub password: String,
    pub folder: String,
    /// `renewed` for a new password of an old account.
    pub renewed: bool,
}

pub(super) struct FtpPage {
    pub rows: Vec<Row>,
    /// The administrator turned the FTP server on.
    pub server_on: bool,
    pub tls_required: bool,
    pub port: u16,
    pub passive: String,
    /// The part of a new user name the site already fixes.
    pub prefix: String,
    pub fresh: Option<Fresh>,
    /// What the form held when it was refused.
    pub suffix: String,
    pub folder: String,
}

fn shown(site: &Site, folder: &FtpFolder) -> String {
    if folder.is_project_root() {
        format!("/{}", site.domain)
    } else {
        format!("/{}/{}", site.domain, folder.as_str())
    }
}

pub(super) async fn load(
    state: &AppState,
    site: &Site,
    fresh: Option<Fresh>,
) -> Result<FtpPage, AppError> {
    let accounts = store::list(&state.pool, site.id, &site.site_user).await?;
    let read = async |name: &str| acpalius_core::db::config::setting(&state.pool, name).await;
    let server_on = read(FTP_SETTING).await?.as_deref() == Some("on");
    let tls_required = read(FTP_TLS_SETTING).await?.as_deref() != Some("off");
    let (low, high) = acpalius_core::ftp::PASSIVE_PORTS;
    Ok(FtpPage {
        rows: accounts
            .iter()
            .map(|account| Row {
                id: account.id,
                name: account.name.as_str().to_owned(),
                folder: shown(site, &account.folder),
                enabled: account.enabled,
            })
            .collect(),
        server_on,
        tls_required,
        port: FTP_PORT,
        passive: format!("{low}-{high}"),
        prefix: format!("{}_", site.site_user),
        fresh,
        suffix: String::new(),
        folder: String::new(),
    })
}

/// The shortest password a person may choose.
const MIN_CHOSEN: usize = 12;

/// The password the person chose, or a random one, and its hash.
fn secret(chosen: &str) -> Result<(String, FtpHash), &'static str> {
    let password = if chosen.is_empty() {
        let mut generated = random_token().map_err(|_| "ftp_failed")?;
        generated.truncate(GENERATED_LENGTH);
        generated
    } else if CHOSEN_LENGTH.contains(&chosen.chars().count())
        // FTP is open to the network: a short password is guessed.
        && chosen.chars().count() >= MIN_CHOSEN
        && !chosen.chars().any(char::is_control)
    {
        chosen.to_owned()
    } else {
        return Err("ftp_password");
    };
    let hash = crypt_password(&password).map_err(|_| "ftp_failed")?;
    let hash = FtpHash::parse(&hash).map_err(|_| "ftp_failed")?;
    Ok((password, hash))
}

fn back(site: &Site, code: &str) -> String {
    if code.is_empty() {
        format!("/sites/{}/ssh#ftp", site.id)
    } else {
        format!("/sites/{}/ssh?error={code}#ftp", site.id)
    }
}

async fn again(
    state: &AppState,
    user: CurrentUser,
    headers: &HeaderMap,
    site: Site,
    error: &str,
    mut ftp: impl FnMut(&mut FtpPage),
    fresh: Option<Fresh>,
) -> Page {
    let mut ftp_page = load(state, &site, fresh).await?;
    ftp(&mut ftp_page);
    let mut page = SiteTemplate::new(state, user, headers, site, "ssh", error).await?;
    page.keys = acpalius_core::db::panel::list_ssh_keys(&state.pool, page.site.id).await?;
    if ftp_page.fresh.is_some() {
        page.keep_task();
    }
    page.ftp = Some(ftp_page);
    render(&page)
}

#[derive(Deserialize)]
struct CreateForm {
    suffix: String,
    #[serde(default)]
    password: String,
    /// `root` for the project folder, otherwise `folder` holds the path.
    #[serde(default)]
    scope: String,
    #[serde(default)]
    folder: String,
}

async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    request: Protected<CreateForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let actor = request.user.username.as_str().to_owned();
    let user = request.user;
    let fields = request.form;
    let typed = (fields.suffix.clone(), fields.folder.clone());
    let refused = |code: &'static str| (code, typed.clone());
    let parsed = (|| {
        let name = FtpName::new(&site.site_user, fields.suffix.trim()).map_err(|_| "ftp_name")?;
        let folder = if fields.scope == "root" {
            FtpFolder::default()
        } else {
            FtpFolder::parse(&fields.folder).map_err(|_| "ftp_folder")?
        };
        let (password, hash) = secret(&fields.password)?;
        Ok::<_, &'static str>((name, folder, password, hash))
    })();
    let (code, form) = match parsed {
        Err(code) => refused(code),
        Ok((name, folder, password, hash)) => {
            let detail = format!(
                "site {}: {} {}",
                site.id,
                name.as_str(),
                shown(&site, &folder)
            );
            let created = store::create(&state.pool, site.id, &name, &folder, &hash).await;
            audit::record(&state, &actor, "ftp.create", &detail, created.is_ok()).await;
            match created {
                Ok(account) => {
                    if !user.is_admin() {
                        accounts::set_added_by(&state.pool, accounts::Added::Ftp, account, user.id)
                            .await?;
                    }
                    let fresh = Fresh {
                        name: name.as_str().to_owned(),
                        password,
                        folder: shown(&site, &folder),
                        renewed: false,
                    };
                    return again(&state, user, &headers, site, "", |_| {}, Some(fresh)).await;
                }
                Err(DbError::NotFound) => return not_found(),
                Err(DbError::LimitExceeded) => refused("ftp_limit"),
                Err(DbError::Conflict) => refused("ftp_taken"),
                Err(error) => return Err(error.into()),
            }
        }
    };
    again(
        &state,
        user,
        &headers,
        site,
        code,
        |page| {
            page.suffix.clone_from(&form.0);
            page.folder.clone_from(&form.1);
        },
        None,
    )
    .await
}

#[derive(Deserialize)]
struct PasswordForm {
    #[serde(default)]
    password: String,
}

async fn password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((id, account)): Path<(String, i64)>,
    request: Protected<PasswordForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let user = request.user;
    let actor = user.username.as_str().to_owned();
    let Ok((password, hash)) = secret(&request.form.password) else {
        return redirect(&back(&site, "ftp_password"));
    };
    let found = store::list(&state.pool, site.id, &site.site_user)
        .await?
        .into_iter()
        .find(|row| row.id == account);
    let Some(found) = found else {
        return not_found();
    };
    let done = store::set_hash(&state.pool, site.id, account, &hash).await;
    let detail = format!("site {}: {}", site.id, found.name.as_str());
    audit::record(&state, &actor, "ftp.password", &detail, done.is_ok()).await;
    match done {
        Ok(()) => {
            let fresh = Fresh {
                name: found.name.as_str().to_owned(),
                password,
                folder: shown(&site, &found.folder),
                renewed: true,
            };
            again(&state, user, &headers, site, "", |_| {}, Some(fresh)).await
        }
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Conflict) => redirect(&back(&site, "ftp_taken")),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
struct ToggleForm {
    #[serde(default)]
    enabled: String,
}

async fn toggle(
    State(state): State<AppState>,
    Path((id, account)): Path<(String, i64)>,
    request: Protected<ToggleForm>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let on = request.form.enabled == "yes";
    let done = store::set_enabled(&state.pool, site.id, account, on).await;
    let detail = format!(
        "site {} account {account} {}",
        site.id,
        if on { "on" } else { "off" }
    );
    audit::record(
        &state,
        request.user.username.as_str(),
        "ftp.toggle",
        &detail,
        done.is_ok(),
    )
    .await;
    finish(&site, done)
}

async fn delete(
    State(state): State<AppState>,
    Path((id, account)): Path<(String, i64)>,
    request: Protected<Nothing>,
) -> Page {
    let Some(site) = find_site(&state, &id).await? else {
        return not_found();
    };
    let done = store::delete(&state.pool, site.id, account).await;
    audit::record(
        &state,
        request.user.username.as_str(),
        "ftp.delete",
        &format!("site {} account {account}", site.id),
        done.is_ok(),
    )
    .await;
    finish(&site, done)
}

fn finish(site: &Site, done: Result<(), DbError>) -> Page {
    match done {
        Ok(()) => redirect(&back(site, "")),
        Err(DbError::NotFound) => not_found(),
        Err(DbError::Conflict) => redirect(&back(site, "ftp_taken")),
        Err(error) => Err(error.into()),
    }
}
