//! The optional sign-in with the server's root login: off by default, turned
//! on by an administrator who confirms their password, checked by the daemon.

#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acpalius_core::admin::ROOT_LOGIN_SETTING;
use acpalius_core::db::{accounts, audit, config};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::Role;
use acpalius_daemon::ipc_server::{Handler, serve_connection};
use axum::http::StatusCode;
use common::{App, Login, PASSWORD};
use tokio::net::UnixListener;

const ROOT_PASSWORD: &str = "the server's root password";

/// A daemon that knows one root password and counts how often it was asked.
#[derive(Default)]
struct Daemon(Mutex<usize>);

impl Handler for Daemon {
    async fn handle(&self, request: DaemonRequest) -> DaemonResponse {
        match request {
            DaemonRequest::VerifyRootLogin { password } => {
                *self.0.lock().unwrap() += 1;
                DaemonResponse::RootLogin {
                    valid: password.expose() == ROOT_PASSWORD,
                }
            }
            _ => DaemonResponse::Done,
        }
    }
}

async fn panel() -> (App, Login, Arc<Daemon>) {
    let app = App::without_two_factor().await;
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

async fn switch(app: &App, login: &Login, enable: &str, password: &str) -> String {
    let reply = app
        .submit(
            "/admin/security/root-login",
            login,
            &[("enable", enable), ("password", password), ("code", "")],
        )
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    reply.header("location").to_owned()
}

async fn root_signs_in(app: &App, password: &str) -> Option<String> {
    let reply = app.attempt("root", password, "").await;
    (reply.status == StatusCode::SEE_OTHER).then(|| {
        reply
            .header("set-cookie")
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    })
}

#[tokio::test]
async fn it_is_off_by_default_and_the_daemon_is_not_even_asked() {
    let (app, login, daemon) = panel().await;
    assert!(root_signs_in(&app, ROOT_PASSWORD).await.is_none());
    assert_eq!(*daemon.0.lock().unwrap(), 0);
    let page = app
        .get("/admin/security/root-login", Some(&login))
        .await
        .body;
    assert!(page.contains("action=\"/admin/security/root-login\""));
    assert!(page.contains("name=\"enable\" value=\"yes\""));
}

#[tokio::test]
async fn turning_it_on_needs_the_administrators_own_password() {
    let (app, login, _) = panel().await;
    let back = switch(&app, &login, "yes", "not my password at all").await;
    assert_eq!(back, "/admin/security/root-login?error=password");
    assert_eq!(
        config::setting(&app.pool, ROOT_LOGIN_SETTING)
            .await
            .unwrap(),
        None
    );

    let back = switch(&app, &login, "yes", PASSWORD).await;
    assert_eq!(back, "/admin/security/root-login?done=1");
    assert_eq!(
        config::setting(&app.pool, ROOT_LOGIN_SETTING)
            .await
            .unwrap()
            .as_deref(),
        Some("on")
    );
    let entries = audit::latest(&app.pool, 20).await.unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.action == "root_login.on" && entry.actor == "admin")
    );
}

#[tokio::test]
async fn once_on_the_root_password_signs_in_as_an_administrator() {
    let (app, login, daemon) = panel().await;
    switch(&app, &login, "yes", PASSWORD).await;

    assert!(root_signs_in(&app, "a wrong root password").await.is_none());
    let cookie = root_signs_in(&app, ROOT_PASSWORD).await.expect("signed in");
    assert_eq!(*daemon.0.lock().unwrap(), 2);

    // The account made for it is an administrator with no panel password.
    let root = accounts::find_user(&app.pool, "root")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        accounts::role_of(&app.pool, root.id).await.unwrap(),
        Some(Role::Admin)
    );
    assert!(!root.password_hash.starts_with("$argon2"));
    let page = app
        .get(
            "/admin/security",
            Some(&Login {
                cookie,
                csrf: String::new(),
            }),
        )
        .await;
    assert_eq!(page.status, StatusCode::OK);

    // Only the system's password gets in: the hash is no password.
    assert!(root_signs_in(&app, "!").await.is_none());
    // Other names never reach the system check.
    let asked = *daemon.0.lock().unwrap();
    let reply = app.attempt("admin", ROOT_PASSWORD, "").await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(*daemon.0.lock().unwrap(), asked);
}

#[tokio::test]
async fn turning_it_off_closes_the_door_and_ends_the_root_session() {
    let (app, login, _) = panel().await;
    switch(&app, &login, "yes", PASSWORD).await;
    let cookie = root_signs_in(&app, ROOT_PASSWORD).await.unwrap();
    let root = Login {
        cookie,
        csrf: String::new(),
    };
    assert_eq!(
        app.get("/admin/security", Some(&root)).await.status,
        StatusCode::OK
    );

    let back = switch(&app, &login, "no", PASSWORD).await;
    assert_eq!(back, "/admin/security/root-login?done=1");
    assert!(root_signs_in(&app, ROOT_PASSWORD).await.is_none());
    let after = app.get("/admin/security", Some(&root)).await;
    assert_eq!(
        after.status,
        StatusCode::SEE_OTHER,
        "the root session is gone"
    );
    assert_eq!(after.header("location"), "/login");
    let entries = audit::latest(&app.pool, 20).await.unwrap();
    assert!(entries.iter().any(|entry| entry.action == "root_login.off"));
}

#[tokio::test]
async fn an_account_named_root_with_a_password_of_its_own_is_left_alone() {
    let (app, login, daemon) = panel().await;
    let hash = acpalius_core::auth::hash_password("a panel password of its own").unwrap();
    accounts::create_user(
        &app.pool,
        &acpalius_core::validation::Username::parse("root").unwrap(),
        &hash,
    )
    .await
    .unwrap();
    switch(&app, &login, "yes", PASSWORD).await;
    // The system password does not open it, its own password still does.
    assert!(root_signs_in(&app, ROOT_PASSWORD).await.is_none());
    assert!(
        root_signs_in(&app, "a panel password of its own")
            .await
            .is_some()
    );
    assert_eq!(*daemon.0.lock().unwrap(), 0);
}
