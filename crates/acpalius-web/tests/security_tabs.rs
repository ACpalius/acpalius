//! The Security page: an overview of the tools, and one page for each.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::App;

/// Each tool's page and something only that page holds.
const TOOLS: [(&str, &str); 6] = [
    ("firewall", "id=\"firewall\""),
    ("crowdsec", "id=\"crowdsec\""),
    ("malware", "action=\"/admin/security/malware/scan\""),
    ("root-login", "action=\"/admin/security/root-login\""),
    ("two-factor", "id=\"two-factor\""),
    ("api-keys", "action=\"/api-keys\""),
];

#[tokio::test]
async fn the_overview_links_to_the_tools_and_shows_none_of_their_forms() {
    let app = App::new().await;
    let admin = app.login().await;
    let page = app.get("/admin/security", Some(&admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    for (tool, only) in TOOLS {
        assert!(
            page.body
                .contains(&format!("href=\"/admin/security/{tool}\"")),
            "{tool}"
        );
        assert!(!page.body.contains(only), "{tool} is open on the overview");
    }
}

#[tokio::test]
async fn each_tool_has_a_page_of_its_own() {
    let app = App::new().await;
    let admin = app.login().await;
    for (tool, only) in TOOLS {
        let page = app
            .get(&format!("/admin/security/{tool}"), Some(&admin))
            .await;
        assert_eq!(page.status, StatusCode::OK, "{tool}");
        assert!(page.body.contains(only), "{tool}");
        for (other, others) in TOOLS {
            if other != tool {
                assert!(!page.body.contains(others), "{other} shows on {tool}");
            }
        }
    }
}
