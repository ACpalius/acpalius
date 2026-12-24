//! An administrator looking through a manager's account, and one-use links for
//! somebody helping out. Every change made that way is logged under who made it.

use std::net::{IpAddr, SocketAddr};

use acpalius_core::auth::{random_token, token_digest};
use acpalius_core::db::{accounts, support};
use acpalius_core::models::Role;
use askama::Template;
use axum::Router;
use axum::extract::{ConnectInfo, Form, Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{AppendHeaders, IntoResponse, Redirect};
use axum::routing::{get, post};
use serde::Deserialize;

use super::{Nothing, Page, not_found, redirect, render};
use crate::audit;
use crate::auth::limit::address_key;
use crate::auth::session::{Protected, open_actor_session, reauthenticate};
use crate::auth::unix_now;
use crate::i18n::{self, Texts};
use crate::state::AppState;

const HOUR: i64 = 60 * 60;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users/{id}/sign-in-as", post(sign_in_as))
        .route("/admin/users/support-link", post(create_link))
        .route("/support/{token}", get(confirm).post(enter))
}

fn signed_in(cookies: [String; 2]) -> Page {
    let cookies = AppendHeaders(cookies.map(|cookie| (header::SET_COOKIE, cookie)));
    Ok((cookies, Redirect::to("/sites")).into_response())
}

/// Administrators only: the guard keeps everybody else out of `/admin`.
async fn sign_in_as(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<Nothing>,
) -> Page {
    let admin = request.user;
    let users = accounts::list_users(&state.pool).await?;
    // Another administrator's account would be theirs to act in, not ours.
    let Some(target) = users
        .into_iter()
        .find(|user| user.id == id && user.role == Role::SiteManager)
    else {
        return not_found();
    };
    let name = target.username.as_str();
    let cookies = open_actor_session(
        &state,
        id,
        name,
        admin.username.as_str(),
        admin.token_hash(),
        HOUR,
    )
    .await?;
    audit::record(&state, admin.username.as_str(), "impersonate", name, true).await;
    signed_in(cookies)
}

#[derive(Deserialize)]
struct LinkForm {
    password: String,
    #[serde(default)]
    code: String,
    /// Empty, or the only address the link works from.
    #[serde(default)]
    ip: String,
}

#[derive(Template)]
#[template(path = "web/support.html")]
struct SupportTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    /// The link to hand over; absent on the page that uses one.
    link: Option<String>,
}

async fn create_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<LinkForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    if reauthenticate(&state, &user, form.password, Some(&form.code))
        .await?
        .is_err()
    {
        return redirect("/admin/users?error=password");
    }
    let ip = form.ip.trim();
    if !ip.is_empty() && ip.parse::<IpAddr>().is_err() {
        return redirect("/admin/users?error=invalid");
    }
    let token = random_token()?;
    let expires = unix_now() + HOUR;
    support::create_link(
        &state.pool,
        &token_digest(&token),
        user.id,
        ip,
        expires,
        None,
    )
    .await?;
    audit::record(&state, user.username.as_str(), "support.link", ip, true).await;
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    render(&SupportTemplate {
        t: i18n::from_request(&headers),
        csrf: None,
        account: String::new(),
        admin: false,
        link: Some(format!("{host}/support/{token}")),
    })
}

/// A visit changes nothing, so that a link checker cannot spend the link.
async fn confirm(headers: HeaderMap) -> Page {
    render(&SupportTemplate {
        t: i18n::from_request(&headers),
        csrf: None,
        account: String::new(),
        admin: false,
        link: None,
    })
}

#[derive(Deserialize)]
struct Empty {}

async fn enter(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(token): Path<String>,
    Form(_): Form<Empty>,
) -> Page {
    let peer = peer.ip().to_string();
    // Anyone may post here: unlimited, they would push the log's entries out.
    let limit = format!("support:{}", address_key(&peer));
    if !state.auth.logins.try_acquire(&limit) {
        return redirect("/login");
    }
    let taken = support::take_link(&state.pool, &token_digest(&token), &peer, unix_now()).await?;
    let Some((id, api_key_id)) = taken else {
        audit::record(&state, "support", "login", &peer, false).await;
        return redirect("/login");
    };
    let users = accounts::list_users(&state.pool).await?;
    let Some(user) = users.into_iter().find(|user| user.id == id) else {
        return redirect("/login");
    };
    // Not a name anyone can have, so no account is taken for the guest.
    let cookies =
        open_actor_session(&state, id, user.username.as_str(), "@support", "", HOUR).await?;
    if let Some(key) = api_key_id {
        // Deleting the key then ends the session it gave out.
        let digest = cookies[0]
            .split_once('=')
            .and_then(|(_, rest)| rest.split(';').next())
            .map(token_digest);
        if let Some(digest) = digest {
            support::set_session_key(&state.pool, &digest, key).await?;
        }
    }
    audit::record(&state, "support", "login", &peer, true).await;
    signed_in(cookies)
}
