//! The panel's fonts come from the panel itself, and the footer links to the forum.

mod common;

use axum::http::StatusCode;
use common::App;

#[tokio::test]
async fn the_fonts_and_their_stylesheet_are_served_by_the_panel() {
    let app = App::new().await;
    let css = app.get("/assets/fonts.css", None).await;
    assert_eq!(css.status, StatusCode::OK);
    assert!(css.header("content-type").starts_with("text/css"));
    assert!(css.body.contains("font-family: 'Roboto Condensed'"));
    assert!(css.body.contains("font-family: 'JetBrains Mono'"));

    let font = app
        .get("/assets/fonts/roboto-latin-ext-400-normal.woff2", None)
        .await;
    assert_eq!(font.status, StatusCode::OK);
    assert_eq!(font.header("content-type"), "font/woff2");
    assert!(font.header("cache-control").contains("immutable"));
    assert!(font.body.starts_with("wOF2"));

    // Pages are still never kept.
    let page = app.get("/login", None).await;
    assert_eq!(page.header("cache-control"), "no-store");
}

#[tokio::test]
async fn nothing_but_the_fonts_can_be_asked_for_under_the_font_path() {
    let app = App::new().await;
    for uri in [
        "/assets/fonts/missing.woff2",
        "/assets/fonts/roboto-latin-400-normal.ttf",
        "/assets/fonts/..%2Ftokens.css",
        "/assets/fonts/%2e%2e%2fbase.css",
        "/assets/fonts/.woff2",
    ] {
        let reply = app.get(uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn every_page_loads_the_fonts_and_names_no_other_host() {
    let app = App::new().await;
    let login = app.get("/login", None).await;
    assert!(login.body.contains("href=\"/assets/fonts.css\""));
    let admin = app.login().await;
    let page = app.get("/sites", Some(&admin)).await;
    assert!(page.body.contains("href=\"/assets/fonts.css\""));
    for other in ["fonts.googleapis.com", "fonts.gstatic.com", "cdn."] {
        assert!(!page.body.contains(other), "{other}");
    }
}

#[tokio::test]
async fn the_footer_links_to_the_forum() {
    let app = App::new().await;
    let admin = app.login().await;
    let page = app.get("/sites", Some(&admin)).await;
    assert!(
        page.body.contains(
            "<a href=\"https://www.cpalius.com/tr/forums/forum/acpalius\" rel=\"noreferrer\">CPalius Forum</a>"
        ),
        "{}",
        page.body
    );
}
