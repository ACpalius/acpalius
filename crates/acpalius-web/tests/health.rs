//! The dashboard scores how well the server is set up, offers to fix what is
//! open, and stops offering when asked.

#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::admin::{FIREWALL_SETTING, PANEL_DOMAIN_SETTING};
use acpalius_core::db::config;
use axum::http::StatusCode;
use common::App;

/// The checklist alone: the menu links to some of the same pages.
fn list(page: &str) -> &str {
    let start = page.find("acp-health-list").unwrap();
    &page[start..start + page[start..].find("</ul>").unwrap()]
}

#[tokio::test]
async fn an_item_is_done_once_its_setting_is_made() {
    let app = App::new().await;
    let admin = app.login().await;
    let reply = app.get("/admin/health", Some(&admin)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let page = list(&reply.body);
    // Open: a link to where it is done.
    assert!(page.contains("href=\"/admin/security/firewall\""));
    // This administrator has two-factor on already.
    assert!(!page.contains("href=\"/admin/security/two-factor\""));

    config::set_setting(&app.pool, FIREWALL_SETTING, "1")
        .await
        .unwrap();
    config::set_setting(&app.pool, PANEL_DOMAIN_SETTING, "panel.example.com")
        .await
        .unwrap();
    let reply = app.get("/admin/health", Some(&admin)).await;
    let page = list(&reply.body);
    assert!(!page.contains("href=\"/admin/security/firewall\""));
    assert!(page.contains("href=\"/sites\""));
}

#[tokio::test]
async fn two_factor_is_asked_for_when_it_is_off() {
    let app = App::without_two_factor().await;
    let admin = app.login().await;
    let reply = app.get("/admin/health", Some(&admin)).await;
    assert!(list(&reply.body).contains("href=\"/admin/security/two-factor\""));
}

#[tokio::test]
async fn the_dashboard_shows_the_score_and_the_dialog_until_it_is_dismissed() {
    let app = App::new().await;
    let admin = app.login().await;
    let page = app.get("/", Some(&admin)).await;
    assert!(page.body.contains("href=\"/admin/health\""));
    assert!(page.body.contains("id=\"modal-setup\""));
    assert!(page.body.contains('%'));

    let reply = app.submit("/admin/health/dismiss", &admin, &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let page = app.get("/", Some(&admin)).await;
    assert!(!page.body.contains("id=\"modal-setup\""));
    // The score stays.
    assert!(page.body.contains("href=\"/admin/health\""));
}

#[tokio::test]
async fn the_health_page_is_for_administrators_only() {
    let app = App::new().await;
    let page = app.get("/admin/health", None).await;
    assert_ne!(page.status, StatusCode::OK);
}
