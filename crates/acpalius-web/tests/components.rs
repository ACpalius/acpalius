//! The shared components of section 3 of docs/UI-SPEC.md, as served.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use acpalius_core::db::panel;
use axum::http::StatusCode;
use common::{App, Login};

async fn with_site() -> (App, Login, String) {
    let app = App::new().await;
    let login = app.login().await;
    let fields = [
        ("domain", "example.com"),
        ("framework", "laravel"),
        ("php_version", "8.4"),
        ("memory_limit_mb", "512"),
        ("cpu_quota_pct", "100"),
    ];
    app.submit("/sites", &login, &fields).await;
    let id = panel::list_sites(&app.pool).await.unwrap()[0].id;
    (app, login, id.to_string())
}

/// Every `<form …>…</form>` of a page.
fn forms(html: &str) -> Vec<&str> {
    html.split("<form ")
        .skip(1)
        .map(|rest| rest.split_once("</form>").unwrap().0)
        .collect()
}

#[tokio::test]
async fn every_form_that_changes_something_carries_the_token() {
    let (app, login, id) = with_site().await;
    let pages = [
        "/sites".to_owned(),
        format!("/sites/{id}/settings"),
        format!("/sites/{id}/databases"),
        format!("/sites/{id}/cache"),
        format!("/sites/{id}/security"),
        format!("/sites/{id}/ssh"),
        "/admin/users".to_owned(),
        "/admin/security".to_owned(),
        "/admin/settings".to_owned(),
        "/account".to_owned(),
    ];
    for page in pages {
        let body = app.get(&page, Some(&login)).await.body;
        let posting: Vec<&str> = forms(&body)
            .into_iter()
            .filter(|form| form.starts_with("method=\"post\""))
            .collect();
        assert!(!posting.is_empty(), "{page}");
        for form in posting {
            assert!(form.contains("name=\"_csrf\""), "{page}: {form}");
        }
    }
}

#[tokio::test]
async fn a_site_page_starts_with_its_strip_and_marks_the_open_tab() {
    let (app, login, id) = with_site().await;
    let body = app.get(&format!("/sites/{id}"), Some(&login)).await.body;
    assert!(body.contains("class=\"acp-strip"));
    assert!(body.contains("href=\"http://example.com\""));
    assert!(body.contains("data-copy=\"example\""));
    assert!(body.contains("PHP 8.4 · Laravel"));
    assert!(body.contains(&format!("hx-get=\"/sites/{id}/usage\"")));
    assert!(body.contains(&format!(
        "href=\"/sites/{id}\" class=\"active\" aria-current=\"page\""
    )));
    // With no daemon to ask, the live figure says so instead of showing zero.
    let usage = app.get(&format!("/sites/{id}/usage"), Some(&login)).await;
    assert_eq!(usage.status, StatusCode::OK);
    assert!(usage.body.contains("data-usage=\"none\""));
}

#[tokio::test]
async fn deleting_a_site_asks_for_its_domain_in_the_dialog() {
    let (app, login, id) = with_site().await;
    let body = app
        .get(&format!("/sites/{id}/settings"), Some(&login))
        .await
        .body;
    assert!(body.contains("<dialog class=\"acp-dialog\" id=\"confirm-dialog\""));
    assert!(body.contains("data-expect=\"example.com\""));
    assert!(body.contains("x-bind:disabled=\"blocked\""));
    // Nothing typed, nothing deleted: without the script the field is empty.
    let reply = app
        .submit(&format!("/sites/{id}/delete"), &login, &[("confirm", "")])
        .await;
    assert_eq!(
        reply.header("location"),
        format!("/sites/{id}/settings?error=confirm")
    );
}

#[tokio::test]
async fn the_styleguide_shows_every_component_to_the_administrator_only() {
    let app = App::new().await;
    let guest = app.get("/_styleguide", None).await;
    assert_eq!(guest.status, StatusCode::SEE_OTHER);
    let login = app.login().await;
    let page = app.get("/_styleguide", Some(&login)).await;
    assert_eq!(page.status, StatusCode::OK);
    for class in [
        "acp-page-header",
        "acp-card-header",
        "acp-tabs",
        "card-table",
        "acp-field",
        "data-generate",
        "acp-badge",
        "acp-strip",
        "data-confirm",
    ] {
        assert!(page.body.contains(class), "{class}");
    }
}
