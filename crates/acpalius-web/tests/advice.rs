//! The dashboard says what is left to do, and stops saying it once done.

#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::admin::{FIREWALL_SETTING, PANEL_DOMAIN_SETTING};
use acpalius_core::db::config;
use common::App;

/// The card alone: the menu links to the same pages.
fn card(page: &str) -> &str {
    let start = page.find("id=\"advice\"").unwrap();
    &page[start..start + page[start..].find("</ul>").unwrap()]
}

#[tokio::test]
async fn an_item_leaves_the_list_once_it_is_done() {
    let app = App::new().await;
    let admin = app.login().await;
    let body = app.get("/", Some(&admin)).await.body;
    let page = card(&body);
    assert!(page.contains("id=\"advice\""));
    assert!(page.contains("href=\"/admin/security/firewall\""));
    // This administrator has two-factor on already.
    assert!(!page.contains("href=\"/admin/security/two-factor\""));

    config::set_setting(&app.pool, FIREWALL_SETTING, "1")
        .await
        .unwrap();
    config::set_setting(&app.pool, PANEL_DOMAIN_SETTING, "panel.example.com")
        .await
        .unwrap();
    let body = app.get("/", Some(&admin)).await.body;
    let page = card(&body);
    assert!(!page.contains("href=\"/admin/security/firewall\""));
    assert!(page.contains("href=\"/sites\""));
}

#[tokio::test]
async fn two_factor_is_asked_for_when_it_is_off() {
    let app = App::without_two_factor().await;
    let admin = app.login().await;
    let body = app.get("/", Some(&admin)).await.body;
    let page = card(&body);
    assert!(page.contains("href=\"/admin/security/two-factor\""));
}
