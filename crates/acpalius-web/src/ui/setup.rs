//! The first-run page: the person who installs the panel makes the first
//! administrator here. It exists only while no account does.

use std::net::SocketAddr;

use acpalius_core::db::accounts;
use acpalius_core::validation::Username;
use askama::Template;
use axum::Router;
use axum::extract::{ConnectInfo, Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect};
use axum::routing::get;
use serde::Deserialize;

use super::Page;
use crate::auth::session::{hash_new_password, open_session};
use crate::i18n::{self, Texts};
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/setup", get(page).post(create))
}

#[derive(Template)]
#[template(path = "web/setup.html")]
struct SetupTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    username: String,
    error: Option<&'static str>,
}

#[derive(Deserialize)]
struct SetupForm {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    again: String,
}

fn form(
    headers: &HeaderMap,
    username: &str,
    error: Option<fn(&'static Texts) -> &'static str>,
) -> SetupTemplate {
    let t = i18n::from_request(headers);
    SetupTemplate {
        t,
        csrf: None,
        account: String::new(),
        admin: false,
        username: username.to_owned(),
        error: error.map(|message| message(t)),
    }
}

async fn page(State(state): State<AppState>, headers: HeaderMap) -> Page {
    if accounts::has_users(&state.pool).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    Ok(Html(form(&headers, "", None).render()?).into_response())
}

async fn create(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(fields): Form<SetupForm>,
) -> Page {
    if accounts::has_users(&state.pool).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    let peer = peer.ip().to_string();
    let refuse = |status: StatusCode, message: fn(&'static Texts) -> &'static str| -> Page {
        let page = form(&headers, fields.username.trim(), Some(message));
        Ok((status, Html(page.render()?)).into_response())
    };
    // Its own key, so guessing here cannot lock the login page.
    if !state.auth.logins.try_acquire(&format!("setup:{peer}")) {
        return refuse(StatusCode::TOO_MANY_REQUESTS, |t| t.login_limited);
    }
    let Ok(username) = Username::parse(fields.username.trim()) else {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, |t| t.setup_bad_username);
    };
    if fields.password != fields.again {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, |t| t.setup_mismatch);
    }
    let Some(hash) = hash_new_password(&state, fields.password).await? else {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, |t| t.setup_short);
    };
    // Someone else may have finished first: then this page is gone.
    let Some(id) = accounts::create_first_admin(&state.pool, &username, &hash).await? else {
        return Ok(Redirect::to("/login").into_response());
    };
    tracing::info!(user = %username, "first administrator created");
    let cookie = open_session(&state, id, username.as_str(), &peer).await?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response())
}
