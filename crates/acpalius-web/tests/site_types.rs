//! The kinds of site: what each one opens with, who may make a proxy, and
//! that a site without PHP has no PHP things to do.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::{self, accounts};
use acpalius_core::models::{Role, SiteCountLimit, SiteKind};
use acpalius_core::validation::{SiteId, Username};
use acpalius_web::installed::{Installed, PhpSet};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};

const SERVER: Installed = Installed {
    php: PhpSet::supported(true, true, false),
    mariadb: true,
    postgresql: false,
    redis: true,
    memcached: true,
    varnish: true,
};

fn site(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

async fn add(app: &App, login: &Login, domain: &str, kind: &str, upstream: &str) -> String {
    let fields = [
        ("domain", domain),
        ("kind", kind),
        ("upstream", upstream),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    let reply = app.submit("/sites", login, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let location = reply.header("location").to_owned();
    assert!(
        location.starts_with("/sites/"),
        "{domain} {kind}: {location}"
    );
    location
}

async fn manager_of_site_one(app: &App) -> Login {
    let hash = auth::hash_password(PASSWORD).unwrap();
    accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[site(1)],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let reply = app.attempt("helper", PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let cookie = reply.header("set-cookie").split(';').next().unwrap();
    let login = Login {
        cookie: cookie.to_owned(),
        csrf: String::new(),
    };
    let page = app.get("/account", Some(&login)).await;
    let csrf = page
        .body
        .split("name=\"_csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();
    Login { csrf, ..login }
}

#[tokio::test]
async fn each_kind_is_stored_as_chosen() {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    add(&app, &admin, "php.example.com", "php", "").await;
    add(&app, &admin, "wp.example.com", "wordpress", "").await;
    add(&app, &admin, "static.example.com", "static", "").await;
    add(
        &app,
        &admin,
        "proxy.example.com",
        "proxy",
        "http://203.0.113.10:3000",
    )
    .await;

    let kinds: Vec<SiteKind> = {
        let mut kinds = Vec::new();
        for id in 1..=4 {
            kinds.push(db::get_site(&app.pool, site(id)).await.unwrap().kind);
        }
        kinds
    };
    assert_eq!(kinds[0], SiteKind::Php);
    assert_eq!(kinds[1], SiteKind::Wordpress);
    assert_eq!(kinds[2], SiteKind::Static);
    assert_eq!(kinds[3].name(), "proxy");
    assert_eq!(
        kinds[3].upstream().map(|upstream| upstream.as_str()),
        Some("http://203.0.113.10:3000")
    );
}

#[tokio::test]
async fn a_proxy_needs_an_administrator_and_a_public_address() {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    add(&app, &admin, "mine.example.com", "php", "").await;
    let manager = manager_of_site_one(&app).await;

    for upstream in ["http://203.0.113.10:3000", ""] {
        let fields = [
            ("domain", "p.example.com"),
            ("kind", "proxy"),
            ("upstream", upstream),
        ];
        let reply = app.submit("/sites", &manager, &fields).await;
        assert_eq!(reply.header("location"), "/sites?error=invalid");
    }
    for upstream in [
        "http://127.0.0.1:8870",
        "http://localhost",
        "http://169.254.169.254",
        "ftp://203.0.113.10",
        "http://203.0.113.10/path",
        "",
    ] {
        let fields = [
            ("domain", "p.example.com"),
            ("kind", "proxy"),
            ("upstream", upstream),
        ];
        let reply = app.submit("/sites", &admin, &fields).await;
        assert_eq!(
            reply.header("location"),
            "/sites?error=invalid",
            "{upstream:?}"
        );
    }
    assert!(db::get_site(&app.pool, site(2)).await.is_err());
}

#[tokio::test]
async fn a_site_without_php_has_no_php_tabs_cards_or_actions() {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    add(&app, &admin, "static.example.com", "static", "").await;
    add(&app, &admin, "php.example.com", "php", "").await;

    for tab in ["", "/settings", "/ssl"] {
        let page = app.get(&format!("/sites/1{tab}"), Some(&admin)).await;
        assert_eq!(page.status, StatusCode::OK, "{tab}");
        for gone in ["/sites/1/cron", "/sites/1/databases", "/sites/1/cache"] {
            assert!(!page.body.contains(gone), "{tab} still links {gone}");
        }
    }
    let settings = app.get("/sites/1/settings", Some(&admin)).await;
    assert!(!settings.body.contains("action=\"/sites/1/php\""));
    let php_settings = app.get("/sites/2/settings", Some(&admin)).await;
    assert!(php_settings.body.contains("action=\"/sites/2/php\""));
    let php = app.get("/sites/2", Some(&admin)).await;
    assert!(php.body.contains("/sites/2/cron"));

    let cron = [("kind", "laravel_schedule"), ("preset", "hourly")];
    assert_eq!(
        app.submit("/sites/1/cron", &admin, &cron).await.status,
        StatusCode::NOT_FOUND
    );
    let database = [("engine", "mariadb"), ("name", "shop")];
    assert_eq!(
        app.submit("/sites/1/databases", &admin, &database)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn nothing_is_installed_from_the_dashboard() {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    add(&app, &admin, "wp.example.com", "wordpress", "").await;
    add(&app, &admin, "php.example.com", "php", "").await;

    for id in [1, 2] {
        let page = app.get(&format!("/sites/{id}"), Some(&admin)).await;
        assert!(!page.body.contains(&format!("/sites/{id}/wordpress")));
        assert!(!page.body.contains(&format!("/sites/{id}/apps")));
    }
}

#[tokio::test]
async fn a_new_site_with_an_application_needs_an_administrator() {
    let app = App::with_installed(SERVER).await;
    let admin = app.login().await;
    let short = [
        ("domain", "shop.example.com"),
        ("kind", "joomla"),
        ("php_version", "8.3"),
        ("admin_user", "editor"),
        ("app_password", "x"),
    ];
    let reply = app.submit("/sites", &admin, &short).await;
    assert_eq!(reply.header("location"), "/sites?error=invalid");
    let sites = app.get("/sites", Some(&admin)).await;
    assert!(!sites.body.contains("shop.example.com"));
}
