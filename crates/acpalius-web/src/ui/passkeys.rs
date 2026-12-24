//! Adding and removing passkeys, and signing in with one.

use std::net::SocketAddr;

use acpalius_core::db::passkeys::{self, Passkey};
use askama::Template;
use axum::Router;
use axum::extract::{ConnectInfo, Form, Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{get, post};
use data_encoding::BASE64URL_NOPAD;
use serde::Deserialize;

use super::{Page, PageQuery, redirect, render};
use crate::audit;
use crate::auth::limit::address_key;
use crate::auth::passkey::{self, Relying};
use crate::auth::session::{CurrentUser, Protected, open_session, passkey_allowed, reauthenticate};
use crate::i18n::{self, Texts};
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/account/passkeys", get(page).post(add))
        .route("/account/passkeys/{id}/delete", post(remove))
        .route("/login/passkey", post(sign_in))
}

#[derive(Template)]
#[template(path = "web/passkeys.html")]
struct PasskeysTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
    error: Option<&'static str>,
    passkeys: Vec<Passkey>,
    challenge: String,
}

async fn page(
    user: CurrentUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Page {
    let t = i18n::from_request(&headers);
    let passkeys = passkeys::list(&state.pool, user.id).await?;
    render(&PasskeysTemplate {
        t,
        account: user.username.as_str().to_owned(),
        admin: user.is_admin(),
        csrf: Some(user.csrf),
        error: t.error(&query.error),
        passkeys,
        challenge: state.auth.challenges.issue(&format!("user:{}", user.id))?,
    })
}

#[derive(Deserialize)]
struct AddForm {
    name: String,
    password: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    credential_id: String,
    #[serde(default)]
    client_data: String,
    #[serde(default)]
    auth_data: String,
    #[serde(default)]
    public_key: String,
}

fn bytes(text: &str) -> Vec<u8> {
    BASE64URL_NOPAD.decode(text.as_bytes()).unwrap_or_default()
}

async fn add(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Protected<AddForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    let back = "/account/passkeys";
    // A passkey signs in on its own, so adding one takes both factors.
    if reauthenticate(&state, &user, form.password, Some(&form.code))
        .await?
        .is_err()
    {
        return redirect(&format!("{back}?error=password"));
    }
    let name = form.name.trim();
    let public_key = bytes(&form.public_key);
    let good = !name.is_empty()
        && name.chars().count() <= 64
        && !bytes(&form.credential_id).is_empty()
        && form.credential_id.len() <= 1400
        && Relying::of(&headers).is_some_and(|relying| {
            passkey::registration_ok(
                &relying,
                &state.auth.challenges,
                &bytes(&form.client_data),
                &bytes(&form.auth_data),
                &public_key,
            )
        });
    if !good {
        return redirect(&format!("{back}?error=invalid"));
    }
    passkeys::add(&state.pool, user.id, name, &form.credential_id, &public_key).await?;
    audit::record(&state, user.username.as_str(), "passkey.add", name, true).await;
    redirect(back)
}

async fn remove(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Protected<RemoveForm>,
) -> Page {
    let (user, form) = (request.user, request.form);
    if reauthenticate(&state, &user, form.password, Some(&form.code))
        .await?
        .is_err()
    {
        return redirect("/account/passkeys?error=password");
    }
    passkeys::delete(&state.pool, user.id, id).await?;
    audit::record(&state, user.username.as_str(), "passkey.remove", "", true).await;
    redirect("/account/passkeys")
}

#[derive(Deserialize)]
struct RemoveForm {
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

#[derive(Deserialize)]
struct SignInForm {
    #[serde(default)]
    credential_id: String,
    #[serde(default)]
    client_data: String,
    #[serde(default)]
    auth_data: String,
    #[serde(default)]
    signature: String,
}

async fn sign_in(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<SignInForm>,
) -> Page {
    let peer = peer.ip().to_string();
    let limit = format!("passkey:{}", address_key(&peer));
    if !state.auth.logins.try_acquire(&limit) {
        return redirect("/login");
    }
    let owner = passkeys::owner(&state.pool, &form.credential_id).await?;
    let proved = match (&owner, Relying::of(&headers)) {
        (Some(owner), Some(relying)) => passkey::assertion_ok(
            &relying,
            &state.auth.challenges,
            &bytes(&form.client_data),
            &bytes(&form.auth_data),
            &bytes(&form.signature),
            &owner.public_key,
        ),
        _ => false,
    };
    let Some(owner) = owner.filter(|_| proved) else {
        audit::record(&state, "?", "login", &peer, false).await;
        return redirect("/login");
    };
    if !passkey_allowed(&state, &owner.username, &owner.password_hash).await? {
        return redirect("/login");
    }
    state.auth.logins.clear(&limit);
    let cookie = open_session(&state, owner.user_id, &owner.username, &peer).await?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response())
}
