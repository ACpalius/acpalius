//! The counts at the top of the dashboard, and of the sites page for a
//! manager.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::auth;
use acpalius_core::db::accounts;
use acpalius_core::models::{Role, SiteCountLimit};
use acpalius_core::validation::{SiteId, Username};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};

fn stat(body: &str, name: &str) -> Option<String> {
    let after = body.split(&format!("data-total=\"{name}\">")).nth(1)?;
    after.split('<').next().map(str::to_owned)
}

async fn setup() -> (App, Login) {
    let app = App::new().await;
    let admin = app.login().await;
    for domain in ["example.com", "shop.example.com", "magaza.com.tr"] {
        let fields = [
            ("domain", domain),
            ("framework", "generic"),
            ("php_version", "8.3"),
            ("memory_limit_mb", "256"),
            ("cpu_quota_pct", "100"),
        ];
        let reply = app.submit("/sites", &admin, &fields).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    }
    (app, admin)
}

#[tokio::test]
async fn the_dashboard_counts_sites_accounts_and_subdomains() {
    let (app, admin) = setup().await;
    let page = app.get("/", Some(&admin)).await;
    assert_eq!(stat(&page.body, "sites").as_deref(), Some("3"));
    assert_eq!(stat(&page.body, "users").as_deref(), Some("1"));
    assert_eq!(stat(&page.body, "subdomains").as_deref(), Some("1"));
}

#[tokio::test]
async fn a_manager_counts_only_their_own_sites() {
    let (app, _) = setup().await;
    let hash = auth::hash_password(PASSWORD).unwrap();
    accounts::create_account(
        &app.pool,
        &Username::parse("helper").unwrap(),
        &hash,
        Role::SiteManager,
        &[SiteId::new(2).unwrap()],
        SiteCountLimit::new(10).unwrap(),
    )
    .await
    .unwrap();
    let reply = app.attempt("helper", PASSWORD, "").await;
    let cookie = reply
        .header("set-cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let manager = Login {
        cookie,
        csrf: String::new(),
    };
    let page = app.get("/sites", Some(&manager)).await;
    assert_eq!(stat(&page.body, "sites").as_deref(), Some("1"));
    assert_eq!(stat(&page.body, "subdomains").as_deref(), Some("1"));
    assert_eq!(stat(&page.body, "users"), None);
}
