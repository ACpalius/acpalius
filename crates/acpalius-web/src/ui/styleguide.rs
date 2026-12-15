//! `/_styleguide`: every shared component on one page, for whoever changes
//! the interface. The values on it are examples, and nothing on it is sent.

use askama::Template;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;

use super::{Page, render};
use crate::auth::session::CurrentUser;
use crate::i18n::{self, Texts};
use crate::state::AppState;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/_styleguide", get(page))
}

#[derive(Template)]
#[template(path = "web/styleguide.html")]
struct StyleguideTemplate {
    t: &'static Texts,
    csrf: Option<String>,
    account: String,
    admin: bool,
}

async fn page(user: CurrentUser, State(_): State<AppState>, headers: HeaderMap) -> Page {
    if !user.is_admin() {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    render(&StyleguideTemplate {
        t: i18n::from_request(&headers),
        account: user.username.as_str().to_owned(),
        admin: true,
        csrf: Some(user.csrf),
    })
}
