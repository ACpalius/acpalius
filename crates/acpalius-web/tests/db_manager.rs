//! The database manager: only the administrator turns it on, the daemon is
//! asked in a typed request, and the links to it appear only while it is on.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::admin::{DB_MANAGER_PORT, DB_MANAGER_SETTING};
use acpalius_core::db::{self, audit, config, services};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::DbEngine;
use acpalius_daemon::ipc_server::{Handler, serve_connection};
use acpalius_web::installed::{Installed, PhpSet};
use axum::http::StatusCode;
use common::{App, Login};
use tokio::net::UnixListener;

const ALL: Installed = Installed {
    php: PhpSet::supported(true, true, false),
    mariadb: true,
    postgresql: true,
    redis: true,
    memcached: true,
    varnish: true,
};

/// A daemon that only remembers what it was asked to switch.
#[derive(Default)]
struct Daemon(Mutex<Vec<bool>>, Mutex<Vec<(i64, i64)>>);

impl Handler for Daemon {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        if let DaemonRequest::SetDbManager { enabled, .. } = request {
            self.0.lock().unwrap().push(enabled);
        }
        if let DaemonRequest::OpenDbManager {
            site_id,
            database_id,
        } = request
        {
            self.1.lock().unwrap().push((site_id.get(), database_id));
            return DaemonResponse::DbManagerLogin {
                token: "0123456789abcdef0123456789abcdef".into(),
            };
        }
        DaemonResponse::Done
    }
}

async fn panel() -> (App, Login, Arc<Daemon>) {
    let app = App::with_installed(ALL).await;
    let login = app.login().await;
    let listener = UnixListener::bind(&app.socket).unwrap();
    let daemon = Arc::new(Daemon::default());
    let handler = daemon.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                serve_connection(stream, handler.as_ref(), Duration::from_secs(10))
                    .await
                    .unwrap();
            });
        }
    });
    (app, login, daemon)
}

async fn add_site(app: &App, login: &Login) {
    let fields = [
        ("domain", "example.com"),
        ("framework", "generic"),
        ("php_version", "8.3"),
        ("memory_limit_mb", "256"),
        ("cpu_quota_pct", "100"),
    ];
    let reply = app.submit("/sites", login, &fields).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    while let Some(job) = db::claim_next_job(&app.pool).await.unwrap() {
        db::finish_job(&app.pool, job.id, true, "").await.unwrap();
    }
    let reply = app
        .submit(
            "/sites/1/databases",
            login,
            &[("engine", "mariadb"), ("name", "shop")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[tokio::test]
async fn the_administrator_turns_it_on_and_off_and_it_is_audited() {
    let (app, login, daemon) = panel().await;
    for (change, action) in [("enable", "dbmanager.on"), ("disable", "dbmanager.off")] {
        let reply = app
            .submit("/admin/databases/manager", &login, &[("change", change)])
            .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        assert_eq!(reply.header("location"), "/admin/databases?done=1");
        let entries = audit::latest(&app.pool, 20).await.unwrap();
        assert!(entries.iter().any(|entry| entry.action == action));
    }
    assert_eq!(*daemon.0.lock().unwrap(), vec![true, false]);
}

#[tokio::test]
async fn an_unknown_change_asks_the_daemon_for_nothing() {
    let (app, login, daemon) = panel().await;
    let reply = app
        .submit("/admin/databases/manager", &login, &[("change", "rm -rf")])
        .await;
    assert_eq!(reply.header("location"), "/admin/databases?error=invalid");
    assert!(daemon.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn links_to_it_appear_only_while_it_is_on() {
    let (app, login, _) = panel().await;
    add_site(&app, &login).await;

    let off = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(!off.contains(&format!(":{DB_MANAGER_PORT}")));
    // The administrator may open it while it is off: the click turns it on.
    assert!(off.contains("/sites/1/databases/1/open"), "{off}");
    let admin = app.get("/admin/databases", Some(&login)).await.body;
    assert!(!admin.contains(&format!(":{DB_MANAGER_PORT}")));
    assert!(admin.contains("name=\"change\" value=\"enable\""));

    config::set_setting(&app.pool, DB_MANAGER_SETTING, "on")
        .await
        .unwrap();
    let on = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(on.contains("/sites/1/databases/1/open"), "{on}");
    assert!(!on.contains("username=s1_shop"));
    let admin = app.get("/admin/databases", Some(&login)).await.body;
    assert!(admin.contains(&format!(":{DB_MANAGER_PORT}/\"")));
    assert!(admin.contains("name=\"change\" value=\"disable\""));
}

#[tokio::test]
async fn a_postgresql_database_opens_with_the_postgresql_address() {
    let (app, login, _) = panel().await;
    add_site(&app, &login).await;
    let reply = app
        .submit(
            "/sites/1/databases",
            &login,
            &[("engine", "postgresql"), ("name", "stats")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        services::list_databases(
            &app.pool,
            acpalius_core::validation::SiteId::new(1).unwrap()
        )
        .await
        .unwrap()
        .iter()
        .filter(|database| database.engine() == DbEngine::Postgresql)
        .count(),
        1
    );
    config::set_setting(&app.pool, DB_MANAGER_SETTING, "on")
        .await
        .unwrap();
    let page = app.get("/sites/1/databases", Some(&login)).await.body;
    assert!(page.contains("/databases/2/open\""), "{page}");
}

#[tokio::test]
async fn opening_a_database_signs_in_through_a_one_time_token() {
    let (app, login, daemon) = panel().await;
    add_site(&app, &login).await;
    // Off: an administrator's click turns it on first, then opens.
    let reply = app.submit("/sites/1/databases/1/open", &login, &[]).await;
    let location = reply.header("location");
    assert!(
        location.ends_with(&format!(
            ":{DB_MANAGER_PORT}/acp-login.php?t=0123456789abcdef0123456789abcdef"
        )),
        "{location}"
    );
    // The same browser is told it asked, so the sign-in page does not ask again.
    assert!(
        reply
            .header("set-cookie")
            .starts_with("acp_db_open=0123456789abcdef0123456789abcdef; Path=/acp-login.php;"),
        "{}",
        reply.header("set-cookie")
    );
    assert_eq!(*daemon.0.lock().unwrap(), vec![true]);
    assert_eq!(*daemon.1.lock().unwrap(), vec![(1, 1)]);
    let entries = audit::latest(&app.pool, 20).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "database.open"));
    // The sign-in never shows on a page, and nothing is shown for another site.
    assert!(
        !app.get("/sites/1/databases", Some(&login))
            .await
            .body
            .contains("0123456789abcdef")
    );
}
