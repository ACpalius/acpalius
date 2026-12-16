//! Signing in with a recovery code when the authenticator is gone.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::accounts;
use axum::http::StatusCode;
use common::{App, PASSWORD, now};

#[tokio::test]
async fn a_recovery_code_signs_in_once() {
    let app = App::without_two_factor().await;
    let login = {
        let reply = app.attempt("admin", PASSWORD, "").await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        let cookie = reply.header("set-cookie").split(';').next().unwrap();
        let mut login = common::Login {
            cookie: cookie.to_owned(),
            csrf: String::new(),
        };
        let page = app.get("/", Some(&login)).await.body;
        let csrf = page.split("name=\"_csrf\" value=\"").nth(1).unwrap();
        login.csrf = csrf.split('"').next().unwrap().to_owned();
        login
    };
    app.submit("/security/2fa/start", &login, &[("password", PASSWORD)])
        .await;
    let user = accounts::find_user(&app.pool, "admin")
        .await
        .unwrap()
        .unwrap();
    let code = auth::totp_code(&user.totp_pending.unwrap(), now()).unwrap();
    let shown = app
        .submit("/security/2fa/confirm", &login, &[("code", &code)])
        .await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
    let block = shown.body.split("<pre class=\"mb-3\">").nth(1).unwrap();
    let codes: Vec<&str> = block.split("</pre>").next().unwrap().lines().collect();
    assert_eq!(codes.iter().filter(|line| !line.is_empty()).count(), 10);

    let typed = codes[0].trim().to_uppercase();
    let first = app.attempt("admin", PASSWORD, &typed).await;
    assert_eq!(first.status, StatusCode::SEE_OTHER, "{}", first.body);
    let again = app.attempt("admin", PASSWORD, &typed).await;
    assert_eq!(again.status, StatusCode::UNAUTHORIZED);
}
