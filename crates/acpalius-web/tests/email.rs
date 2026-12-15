//! The Email tab: what a form may ask for, who may ask, and what is kept.
//! The daemon is a stand-in that records what it is asked.

#![cfg(unix)]
// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::admin::EmailAddress;
use acpalius_core::auth;
use acpalius_core::db::{accounts, audit, panel};
use acpalius_core::dns::{CfId, Zone};
use acpalius_core::email::{
    Action, ActionView, CatchAllInput, CatchAllView, Destination, EmailRule, EmailRuleInput,
    EmailView,
};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse, ErrorCode};
use acpalius_core::models::{Role, SiteCountLimit, SiteStatus};
use acpalius_core::validation::{SiteId, Username};
use acpalius_daemon::ipc_server::{Handler, serve_connection};
use acpalius_web::installed::Installed;
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};
use tokio::net::UnixListener;

const SERVER: Installed = Installed {
    php83: true,
    php84: true,
    php85: false,
    mariadb: false,
    postgresql: false,
    redis: false,
    varnish: false,
};

fn site(id: i64) -> SiteId {
    SiteId::new(id).unwrap()
}

fn hex(n: char) -> CfId {
    CfId::parse(&n.to_string().repeat(32)).unwrap()
}

/// What the stand-in daemon says to a listing, and what it was asked.
struct Recorder {
    asked: Mutex<Vec<DaemonRequest>>,
    listing: Mutex<DaemonResponse>,
}

fn view() -> EmailView {
    EmailView {
        zone: Zone {
            id: hex('a'),
            name: "mine.example.com".into(),
        },
        status: "ready".into(),
        enabled: true,
        rules: vec![EmailRule {
            id: hex('b'),
            name: "Sales line".into(),
            enabled: true,
            local: "sales".into(),
            action: ActionView::Forward("me@example.org".into()),
        }],
        catch_all: Some(CatchAllView {
            enabled: false,
            action: ActionView::Drop,
        }),
        destinations: vec![
            Destination {
                id: hex('1'),
                email: "me@example.org".into(),
                verified: true,
            },
            Destination {
                id: hex('2'),
                email: "new@example.org".into(),
                verified: false,
            },
        ],
    }
}

impl Handler for Recorder {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        if matches!(request, DaemonRequest::EmailList { .. }) {
            self.asked.lock().unwrap().push(request);
            return self.listing.lock().unwrap().clone();
        }
        let unverified = matches!(
            &request,
            DaemonRequest::EmailRuleSave { rule, .. }
                if rule.action == Action::Forward(EmailAddress::parse("new@example.org").unwrap())
        );
        let reads = matches!(
            request,
            DaemonRequest::Ping
                | DaemonRequest::SystemInfo
                | DaemonRequest::CronStatus { .. }
                | DaemonRequest::SiteUsage { .. }
                | DaemonRequest::Metrics { .. }
        );
        if !reads {
            self.asked.lock().unwrap().push(request);
        }
        if reads {
            DaemonResponse::Error {
                code: ErrorCode::Refused,
                message: "not here".into(),
            }
        } else if unverified {
            DaemonResponse::Error {
                code: ErrorCode::Rejected,
                message: "email_unverified".into(),
            }
        } else {
            DaemonResponse::Done
        }
    }
}

struct Panel {
    app: App,
    admin: Login,
    manager: Login,
    daemon: Arc<Recorder>,
}

impl Panel {
    async fn new() -> Self {
        let app = App::with_installed(SERVER).await;
        let admin = app.login().await;
        for domain in ["mine.example.com", "other.example.com"] {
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
        for id in 1..=2 {
            panel::set_site_status(&app.pool, site(id), SiteStatus::Active)
                .await
                .unwrap();
        }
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
        let cookie = reply
            .header("set-cookie")
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let login = Login {
            cookie,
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
        let manager = Login { csrf, ..login };

        let listener = UnixListener::bind(&app.socket).unwrap();
        let daemon = Arc::new(Recorder {
            asked: Mutex::new(Vec::new()),
            listing: Mutex::new(DaemonResponse::Email { view: view() }),
        });
        let handler = daemon.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = handler.clone();
                tokio::spawn(async move {
                    let _ =
                        serve_connection(stream, handler.as_ref(), Duration::from_secs(10)).await;
                });
            }
        });
        Self {
            app,
            admin,
            manager,
            daemon,
        }
    }

    fn asked(&self) -> Vec<DaemonRequest> {
        std::mem::take(&mut *self.daemon.asked.lock().unwrap())
    }

    async fn submit(
        &self,
        login: &Login,
        uri: &str,
        fields: &[(&str, &str)],
    ) -> (StatusCode, String) {
        let reply = self.app.submit(uri, login, fields).await;
        (reply.status, reply.header("location").to_owned())
    }
}

#[tokio::test]
async fn the_tab_shows_what_cloudflare_holds_for_the_domain() {
    let panel = Panel::new().await;
    let admin_id = accounts::find_user(&panel.app.pool, "admin")
        .await
        .unwrap()
        .unwrap()
        .id;
    let page = panel.app.get("/sites/1/email", Some(&panel.admin)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    for part in [
        "sales@mine.example.com",
        "Sales line",
        "me@example.org",
        "new@example.org",
        "action=\"/sites/1/email/rule\"",
        "action=\"/sites/1/email/catch-all\"",
        "action=\"/sites/1/email/destination\"",
        "@mine.example.com",
    ] {
        assert!(page.body.contains(part), "{part}\n{}", page.body);
    }
    // Only a verified address is offered as a place to send to.
    let options = page
        .body
        .matches("<option value=\"new@example.org\"")
        .count();
    assert_eq!(options, 0);
    // The question was asked for the person looking, not for anyone else.
    assert_eq!(
        panel.asked(),
        [DaemonRequest::EmailList {
            user_id: admin_id,
            site_id: site(1)
        }]
    );
}

#[tokio::test]
async fn a_person_without_a_cloudflare_account_is_sent_to_connect_one() {
    let panel = Panel::new().await;
    *panel.daemon.listing.lock().unwrap() = DaemonResponse::Error {
        code: ErrorCode::Rejected,
        message: "dns_no_token".into(),
    };
    let page = panel.app.get("/sites/1/email", Some(&panel.admin)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("/account#cloudflare"), "{}", page.body);
    assert!(!page.body.contains("action=\"/sites/1/email/rule\""));
    *panel.daemon.listing.lock().unwrap() = DaemonResponse::Error {
        code: ErrorCode::Rejected,
        message: "email_apex".into(),
    };
    let page = panel.app.get("/sites/1/email", Some(&panel.admin)).await;
    assert!(page.body.contains("whole Cloudflare zone"), "{}", page.body);
}

#[tokio::test]
async fn the_forms_send_typed_values_of_the_site_and_the_session_account() {
    let panel = Panel::new().await;
    let manager_id = accounts::find_user(&panel.app.pool, "helper")
        .await
        .unwrap()
        .unwrap()
        .id;
    let (status, back) = panel
        .submit(
            &panel.manager,
            "/sites/1/email/rule",
            &[
                ("name", "Sales"),
                ("local", "Sales"),
                ("to", "Me@Example.org"),
                ("enabled", "yes"),
                // Neither of these is listened to.
                ("user_id", "1"),
                ("domain", "evil.org"),
            ],
        )
        .await;
    assert_eq!(
        (status, back.as_str()),
        (StatusCode::SEE_OTHER, "/sites/1/email")
    );
    panel
        .submit(
            &panel.manager,
            "/sites/1/email/routing",
            &[("enabled", "yes")],
        )
        .await;
    panel
        .submit(
            &panel.manager,
            "/sites/1/email/catch-all",
            &[("to", "drop"), ("enabled", "yes")],
        )
        .await;
    panel
        .submit(
            &panel.manager,
            "/sites/1/email/destination",
            &[("email", "Friend@Example.org")],
        )
        .await;
    panel
        .submit(
            &panel.manager,
            "/sites/1/email/destination/delete",
            &[("destination_id", &"2".repeat(32))],
        )
        .await;
    panel
        .submit(
            &panel.manager,
            "/sites/1/email/rule/delete",
            &[("rule_id", &"b".repeat(32))],
        )
        .await;
    let user_id = manager_id;
    let rule = EmailRuleInput::new(
        "Sales",
        "sales",
        Action::Forward(EmailAddress::parse("me@example.org").unwrap()),
        true,
    )
    .unwrap();
    assert_eq!(
        panel.asked(),
        [
            DaemonRequest::EmailRuleSave {
                user_id,
                site_id: site(1),
                rule_id: None,
                rule,
            },
            DaemonRequest::EmailSetRouting {
                user_id,
                site_id: site(1),
                enabled: true,
            },
            DaemonRequest::EmailCatchAll {
                user_id,
                site_id: site(1),
                catch_all: CatchAllInput {
                    action: Action::Drop,
                    enabled: true,
                },
            },
            DaemonRequest::EmailDestinationAdd {
                user_id,
                site_id: site(1),
                address: EmailAddress::parse("friend@example.org").unwrap(),
            },
            DaemonRequest::EmailDestinationDelete {
                user_id,
                site_id: site(1),
                destination_id: hex('2'),
            },
            DaemonRequest::EmailRuleDelete {
                user_id,
                site_id: site(1),
                rule_id: hex('b'),
            },
        ]
    );
    let entries = audit::latest(&panel.app.pool, 20).await.unwrap();
    for action in [
        "email.rule_save",
        "email.routing_on",
        "email.catch_all",
        "email.destination_add",
        "email.destination_delete",
        "email.rule_delete",
    ] {
        assert!(
            entries.iter().any(|e| e.action == action
                && e.success
                && e.actor == "helper"
                && e.detail.contains("site 1")),
            "{action}"
        );
    }
}

#[tokio::test]
async fn an_address_outside_the_domain_or_a_bad_value_never_reaches_the_daemon() {
    let panel = Panel::new().await;
    for fields in [
        // A whole address is not a local part, and no other domain can be named.
        vec![("local", "sales@evil.org"), ("to", "drop")],
        vec![("local", "a b"), ("to", "drop")],
        vec![("local", ""), ("to", "drop")],
        vec![("local", "sales"), ("to", "not an address")],
        vec![("local", "sales"), ("to", "drop"), ("id", "xyz")],
        vec![("local", "sales"), ("to", "drop"), ("name", "x\ny")],
    ] {
        let (status, back) = panel
            .submit(&panel.admin, "/sites/1/email/rule", &fields)
            .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(back, "/sites/1/email?error=dns_invalid", "{fields:?}");
    }
    let (_, back) = panel
        .submit(&panel.admin, "/sites/1/email/catch-all", &[("to", "nope")])
        .await;
    assert_eq!(back, "/sites/1/email?error=dns_invalid");
    let (_, back) = panel
        .submit(
            &panel.admin,
            "/sites/1/email/destination",
            &[("email", "x")],
        )
        .await;
    assert_eq!(back, "/sites/1/email?error=dns_invalid");
    let (_, back) = panel
        .submit(
            &panel.admin,
            "/sites/1/email/rule/delete",
            &[("rule_id", "../1")],
        )
        .await;
    assert_eq!(back, "/sites/1/email?error=dns_invalid");
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn a_refusal_is_shown_by_its_code_and_noted_as_failed() {
    let panel = Panel::new().await;
    let (_, back) = panel
        .submit(
            &panel.admin,
            "/sites/1/email/rule",
            &[("local", "sales"), ("to", "new@example.org")],
        )
        .await;
    assert_eq!(back, "/sites/1/email?error=email_unverified");
    let page = panel
        .app
        .get("/sites/1/email?error=email_unverified", Some(&panel.admin))
        .await;
    assert!(
        page.body.contains("has not been verified yet"),
        "{}",
        page.body
    );
    let entries = audit::latest(&panel.app.pool, 5).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e.action == "email.rule_save" && !e.success)
    );
}

#[tokio::test]
async fn a_manager_cannot_reach_the_email_of_a_site_that_is_not_theirs() {
    let panel = Panel::new().await;
    let page = panel.app.get("/sites/1/email", Some(&panel.manager)).await;
    assert_eq!(page.status, StatusCode::OK);
    let other = panel.app.get("/sites/2/email", Some(&panel.manager)).await;
    assert_eq!(other.status, StatusCode::FORBIDDEN);
    panel.asked();
    for uri in [
        "/sites/2/email/routing",
        "/sites/2/email/rule",
        "/sites/2/email/rule/delete",
        "/sites/2/email/catch-all",
        "/sites/2/email/destination",
        "/sites/2/email/destination/delete",
    ] {
        let reply = panel
            .app
            .submit(
                uri,
                &panel.manager,
                &[
                    ("local", "sales"),
                    ("to", "drop"),
                    ("email", "a@example.org"),
                    ("enabled", "yes"),
                    ("rule_id", &"b".repeat(32)),
                    ("destination_id", &"2".repeat(32)),
                ],
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(panel.asked().is_empty());
}

#[tokio::test]
async fn no_token_or_secret_is_on_the_page_or_in_the_audit_trail() {
    let panel = Panel::new().await;
    panel
        .submit(
            &panel.admin,
            "/sites/1/email/destination",
            &[("email", "friend@example.org")],
        )
        .await;
    let page = panel.app.get("/sites/1/email", Some(&panel.admin)).await;
    let entries = audit::latest(&panel.app.pool, 20).await.unwrap();
    let page = page.body.to_ascii_lowercase();
    assert!(!page.contains("bearer") && !page.contains("authorization"));
    for entry in entries {
        let text = format!("{} {}", entry.action, entry.detail).to_ascii_lowercase();
        assert!(
            !text.contains("token") && !text.contains("bearer"),
            "{text}"
        );
    }
}
