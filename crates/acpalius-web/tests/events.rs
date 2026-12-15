//! What the watchdog reports, as the panel shows it, and where it is sent.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::db::events::{self, Severity};
use axum::http::StatusCode;
use common::App;

#[tokio::test]
async fn the_bell_counts_what_nobody_has_read() {
    let app = App::new().await;
    let login = app.login().await;
    events::record(
        &app.pool,
        Severity::Critical,
        "openresty.service",
        "openresty.service did not come back",
        true,
    )
    .await
    .unwrap();

    let page = app.get("/admin/events", Some(&login)).await.body;
    assert!(page.contains("data-unread>1</span>"));
    assert!(page.contains("openresty.service did not come back"));
    assert!(page.contains("class=\"acp-unread\""));

    let reply = app.submit("/admin/events/read", &login, &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let page = app.get("/admin/events", Some(&login)).await.body;
    assert!(page.contains("data-unread>0</span>"));
    assert!(!page.contains("class=\"acp-unread\""));
    assert!(page.contains("openresty.service did not come back"));
}

#[tokio::test]
async fn the_settings_page_has_a_mail_form() {
    let app = App::new().await;
    let login = app.login().await;
    let page = app.get("/admin/settings", Some(&login)).await.body;
    for name in ["host", "port", "username", "password", "from", "to"] {
        assert!(page.contains(&format!("name=\"{name}\"")), "{name}");
    }
    // A target that does not validate never reaches the daemon.
    let fields = [
        ("channel", "email"),
        ("host", "mail.example.com"),
        ("port", "0"),
        ("username", "ops"),
        ("password", "secret"),
        ("from", "panel@example.com"),
        ("to", "ops@example.com"),
    ];
    let reply = app.submit("/admin/settings/notify", &login, &fields).await;
    assert_eq!(reply.header("location"), "/admin/settings?error=invalid");
}
