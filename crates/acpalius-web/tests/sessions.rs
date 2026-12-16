//! Login, sessions and the guards in front of every page.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{App, PASSWORD, encode, now};

#[tokio::test]
async fn pages_require_a_session() {
    let app = App::new().await;
    for uri in [
        "/",
        "/sites",
        "/sites/1",
        "/sites/1/ssh",
        "/sites/1/files",
        "/sites/1/fs/list",
        "/sites/1/fs/file?path=current",
        "/admin/users",
        "/admin/settings",
    ] {
        let reply = app.get(uri, None).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(reply.header("location"), "/login", "{uri}");
    }
    let forged = common::Login {
        cookie: format!("acp_session={}", "a".repeat(64)),
        csrf: String::new(),
    };
    assert_eq!(
        app.get("/", Some(&forged)).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        app.post("/sites", None, &[]).await.status,
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn login_needs_password_and_totp_and_reveals_nothing() {
    let app = App::new().await;
    let code = auth::totp_code(&app.secret, now()).unwrap();
    let mut failures = Vec::new();
    for (user, password, code) in [
        ("admin", "wrong password!!", code.as_str()),
        ("nobody", PASSWORD, code.as_str()),
        ("admin", PASSWORD, "000000"),
    ] {
        let reply = app.attempt(user, password, code).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(reply.header("set-cookie"), "");
        // Only the passkey challenge differs from page to page.
        let challenge = reply.body.split("data-challenge=\"").nth(1).unwrap();
        let challenge = challenge.split('"').next().unwrap();
        failures.push(reply.body.replace(challenge, ""));
    }
    assert!(failures.windows(2).all(|pair| pair[0] == pair[1]));

    let reply = app.attempt("admin", PASSWORD, &code).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.header("location"), "/");
    let cookie = reply.header("set-cookie");
    for part in ["acp_session=", "HttpOnly", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(part), "{cookie}");
    }
}

#[tokio::test]
async fn without_two_factor_the_password_is_enough() {
    let app = App::without_two_factor().await;
    let wrong = app.attempt("admin", "wrong password!!", "").await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let reply = app.attempt("admin", PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert!(reply.header("set-cookie").starts_with("acp_session="));
}

#[tokio::test]
async fn with_two_factor_an_empty_code_is_refused() {
    let app = App::new().await;
    let reply = app.attempt("admin", PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_totp_code_works_only_once() {
    let app = App::new().await;
    let code = auth::totp_code(&app.secret, now()).unwrap();
    assert_eq!(
        app.attempt("admin", PASSWORD, &code).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        app.attempt("admin", PASSWORD, &code).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn repeated_failures_lock_the_login_for_a_while() {
    let app = App::new().await;
    for _ in 0..5 {
        let reply = app.attempt("admin", "wrong password!!", "000000").await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    let code = auth::totp_code(&app.secret, now()).unwrap();
    let reply = app.attempt("admin", PASSWORD, &code).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn logout_ends_the_session() {
    let app = App::new().await;
    let login = app.login().await;
    let reply = app.submit("/logout", &login, &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.header("set-cookie").contains("Max-Age=0"));
    assert_eq!(
        app.get("/", Some(&login)).await.status,
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn forms_without_the_csrf_token_are_refused() {
    let app = App::new().await;
    let login = app.login().await;
    for csrf in ["", "0000"] {
        let reply = app.post("/logout", Some(&login), &[("_csrf", csrf)]).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(app.get("/", Some(&login)).await.status, StatusCode::OK);
}

#[tokio::test]
async fn foreign_host_names_and_origins_are_refused() {
    let app = App::new().await;
    // DNS rebinding: the request arrives on loopback under another name.
    for host in [
        "evil.example.com",
        "127.0.0.1.evil.com:8870",
        "localhost.evil.com",
        "203.0.113.7.evil.com:8870",
        "203.0.113.7@evil.com",
    ] {
        let request = Request::get("/login")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.send(request).await.status,
            StatusCode::MISDIRECTED_REQUEST,
            "{host}"
        );
    }
    // The panel is signed in to by the server's IP address until it has a domain.
    for host in [
        "localhost:9000",
        "[::1]:8870",
        "127.0.0.1",
        "203.0.113.7:8870",
        "[2001:db8::1]:8870",
    ] {
        let request = Request::get("/login")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.send(request).await.status, StatusCode::OK, "{host}");
    }

    let request = Request::post("/login")
        .header(header::ORIGIN, "http://evil.example.com")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(encode(&[("username", "admin")])))
        .unwrap();
    assert_eq!(app.send(request).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let app = App::new().await;
    let reply = app.get("/login", None).await;
    let csp = reply.header("content-security-policy");
    assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'"));
    assert!(!csp.contains("unsafe"));
    assert_eq!(reply.header("x-content-type-options"), "nosniff");
    assert_eq!(reply.header("x-frame-options"), "DENY");
    // With "no-referrer" browsers send `Origin: null` on the panel's own forms,
    // which the origin check would then refuse.
    assert_eq!(reply.header("referrer-policy"), "same-origin");
    assert_eq!(reply.header("cache-control"), "no-store");
}

#[tokio::test]
async fn scripts_and_styles_are_served_from_the_binary() {
    let app = App::new().await;
    let page = app.get("/login", None).await.body;
    for (file, kind) in [
        ("htmx.min.js", "text/javascript"),
        ("alpine-csp.min.js", "text/javascript"),
        ("app.js", "text/javascript"),
        ("ui.js", "text/javascript"),
        ("tokens.css", "text/css"),
        ("base.css", "text/css"),
        ("layout.css", "text/css"),
        ("components.css", "text/css"),
        ("favicon.png", "image/png"),
        ("icon.png", "image/png"),
        ("logo.png", "image/png"),
    ] {
        assert!(
            page.contains(&format!("/assets/{file}")),
            "{file} not linked"
        );
        let reply = app.get(&format!("/assets/{file}"), None).await;
        assert_eq!(reply.status, StatusCode::OK, "{file}");
        assert!(reply.header("content-type").starts_with(kind), "{file}");
    }
    for missing in ["/assets/nope.js", "/assets/../Cargo.toml"] {
        assert_eq!(app.get(missing, None).await.status, StatusCode::NOT_FOUND);
    }
    // No third party origin is ever contacted.
    assert!(!page.contains("http://") && !page.contains("https://"));
}

#[tokio::test]
async fn the_language_follows_the_cookie_then_the_browser() {
    let app = App::new().await;
    let page = |cookie: &'static str, accept: &'static str| {
        let request = Request::get("/login")
            .header(header::COOKIE, cookie)
            .header(header::ACCEPT_LANGUAGE, accept)
            .body(Body::empty())
            .unwrap();
        app.send(request)
    };
    assert!(page("", "tr-TR,tr;q=0.9").await.body.contains("Giriş yap"));
    assert!(page("", "de-DE").await.body.contains("Log in"));
    assert!(page("acp_lang=en", "tr").await.body.contains("Log in"));
    assert!(
        page("acp_lang=tr", "en")
            .await
            .body
            .contains("<html lang=\"tr\">")
    );

    let reply = app.get("/lang/tr", None).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.header("set-cookie").starts_with("acp_lang=tr;"));
    assert_eq!(
        app.get("/lang/xx", None).await.status,
        StatusCode::NOT_FOUND
    );
}
